//! Task tree semantics: atomic patches, derived group progress, effective priorities,
//! durable revision history, and next-work ordering.

use std::collections::{HashMap, HashSet};

use super::error::{TimelineError, TimelineResult, invalid};
use super::records::{Priority, Task, TaskMode, TaskPatch, TaskRevision, TaskStatus};

pub const PROGRESS_STATES: [&str; 4] = ["done", "active", "pending", "blocked"];

#[derive(Debug, Clone, PartialEq)]
pub struct ProgressPart {
    pub fraction: f64,
    pub leaves: usize,
    pub titles: Vec<String>,
}

impl Default for ProgressPart {
    fn default() -> Self {
        Self {
            fraction: 0.0,
            leaves: 0,
            titles: vec![],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProgressParts {
    pub done: ProgressPart,
    pub active: ProgressPart,
    pub pending: ProgressPart,
    pub blocked: ProgressPart,
}

impl ProgressParts {
    pub fn get_mut(&mut self, state: &str) -> &mut ProgressPart {
        match state {
            "done" => &mut self.done,
            "active" => &mut self.active,
            "blocked" => &mut self.blocked,
            _ => &mut self.pending,
        }
    }
    pub fn get(&self, state: &str) -> &ProgressPart {
        match state {
            "done" => &self.done,
            "active" => &self.active,
            "blocked" => &self.blocked,
            _ => &self.pending,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub progress: f64,
    pub remaining: Option<f64>,
    pub status: TaskStatus,
    pub parts: Option<ProgressParts>,
}

fn remainder_state(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Active => "active",
        TaskStatus::Blocked => "blocked",
        _ => "pending",
    }
}

fn ordered_insert(tasks: &mut Vec<Task>, index_of: &mut HashMap<String, usize>, task: Task) {
    if let Some(index) = index_of.get(&task.id).copied() {
        tasks[index] = task;
    } else {
        index_of.insert(task.id.clone(), tasks.len());
        tasks.push(task);
    }
}

/// Apply an atomic patch batch. Unknown parents, cycles, invalid group mutations, and
/// missing reasons fail without changing the input. Retired descendants are rewritten
/// only when the patch explicitly asks for subtree retirement.
pub fn patch_tasks(
    previous: &[Task],
    patches: &[TaskPatch],
    at: f64,
    limit: usize,
    source: &str,
) -> TimelineResult<Vec<Task>> {
    // `patchSchema` trims identifiers and titles before `patchTasks` sees the batch.
    let normalized_patches: Vec<TaskPatch> = patches
        .iter()
        .map(|patch| {
            let mut patch = patch.clone();
            patch.id = patch.id.trim().to_owned();
            if let Some(parent) = &mut patch.parent {
                if let Some(value) = parent {
                    *value = value.trim().to_owned();
                }
            }
            if let Some(title) = &mut patch.title {
                *title = title.trim().to_owned();
            }
            patch
        })
        .collect();
    let patches = normalized_patches.as_slice();
    if patches.is_empty() {
        return Err(invalid("tasks", "expected a nonempty batch"));
    }
    if patches.len() > limit {
        return Err(invalid(
            "tasks",
            format!("at most {limit} patches per batch"),
        ));
    }

    let mut tasks = previous.to_vec();
    let mut index_of: HashMap<String, usize> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.clone(), i))
        .collect();
    let mut seen = HashSet::new();

    for patch in patches {
        if patch.subtree == Some(true) && patch.status != Some(TaskStatus::Retired) {
            return Err(TimelineError::new(
                "subtree:true requires status:\"retired\" and a note to retire the branch",
            ));
        }
        if !seen.insert(patch.id.clone()) {
            return Err(TimelineError::new(format!("Duplicate task {}", patch.id)));
        }
        let before = index_of.get(&patch.id).map(|&i| tasks[i].clone());
        let done = patch
            .done
            .or_else(|| before.as_ref().map(|task| task.done))
            .unwrap_or([0.0, 1.0]);
        if done[0] > done[1] {
            return Err(TimelineError::new(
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
        let progress_mutation = patch.status.is_some()
            || patch.done.is_some()
            || patch.parent.is_some()
            || patch.time_share.is_some()
            || patch.remaining.is_some();
        if before.is_some()
            && progress_mutation
            && patch
                .note
                .as_deref()
                .is_none_or(|note| note.trim().is_empty())
        {
            return Err(TimelineError::new(format!(
                "Task {} needs a note explaining its change",
                patch.id
            )));
        }
        if source == "edit"
            && matches!(
                status,
                TaskStatus::Blocked | TaskStatus::Paused | TaskStatus::Retired
            )
            && patch
                .note
                .as_deref()
                .is_none_or(|note| note.trim().is_empty())
            && before.as_ref().is_none_or(|task| task.status != status)
        {
            return Err(TimelineError::new(format!(
                "Task {} needs a reason",
                patch.id
            )));
        }
        if before
            .as_ref()
            .is_some_and(|task| task.status == TaskStatus::Retired)
            && patch.status.is_none()
        {
            return Err(TimelineError::new(
                "Restoring a task needs an explicit status",
            ));
        }
        let title = patch
            .title
            .clone()
            .or_else(|| before.as_ref().map(|task| task.title.clone()));
        let Some(title) = title else {
            return Err(invalid("tasks", format!("Task {} needs a title", patch.id)));
        };
        let title = title.trim().to_owned();
        let normalized_done = if status == TaskStatus::Done {
            [done[1], done[1]]
        } else {
            done
        };
        let task = Task {
            id: patch.id.clone(),
            parent: match &patch.parent {
                Some(parent) => parent.clone(),
                None => before.as_ref().and_then(|task| task.parent.clone()),
            },
            title,
            description: patch
                .description
                .clone()
                .or_else(|| before.as_ref().map(|task| task.description.clone()))
                .unwrap_or_default(),
            status,
            done: normalized_done,
            time_share: patch
                .time_share
                .or_else(|| before.as_ref().map(|task| task.time_share))
                .unwrap_or(1.0),
            remaining: if status == TaskStatus::Done {
                Some(0.0)
            } else {
                match &patch.remaining {
                    Some(remaining) => *remaining,
                    None => before.as_ref().and_then(|task| task.remaining),
                }
            },
            mode: patch
                .mode
                .or_else(|| before.as_ref().map(|task| task.mode))
                .unwrap_or(TaskMode::Serial),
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
            created_at: before.as_ref().map_or(at, |task| task.created_at),
            updated_at: at,
            history: before
                .as_ref()
                .map_or_else(Vec::new, |task| task.history.clone()),
        };
        task.validate()?;
        if status == TaskStatus::Pending && task.done[0] != 0.0 {
            return Err(TimelineError::new(
                "Pending tasks cannot have completed units",
            ));
        }
        if status == TaskStatus::Done
            && patch.remaining.is_some()
            && patch.remaining != Some(Some(0.0))
        {
            return Err(TimelineError::new("Done tasks have no remaining work"));
        }
        ordered_insert(&mut tasks, &mut index_of, task);
    }

    if tasks.len() > limit {
        return Err(TimelineError::new(format!(
            "At most {limit} tasks per tree"
        )));
    }

    let lookup: HashMap<String, Task> = tasks
        .iter()
        .map(|task| (task.id.clone(), task.clone()))
        .collect();
    let parent_of = |id: &str| -> TimelineResult<Option<String>> {
        lookup
            .get(id)
            .map(|task| task.parent.clone())
            .ok_or_else(|| TimelineError::new(format!("Unknown parent {id}")))
    };
    for task in &tasks {
        let mut ancestors = HashSet::from([task.id.clone()]);
        let mut parent = task.parent.clone();
        while let Some(id) = parent {
            if !ancestors.insert(id.clone()) {
                return Err(TimelineError::new("Task tree contains a cycle"));
            }
            parent = parent_of(&id)?;
        }
    }

    // Subtree retirement after all parent references validate.
    let retire_roots: Vec<&TaskPatch> = patches
        .iter()
        .filter(|patch| patch.status == Some(TaskStatus::Retired) && patch.subtree == Some(true))
        .collect();
    if !retire_roots.is_empty() {
        let mut retired = HashSet::new();
        for patch in &retire_roots {
            retired.insert(patch.id.clone());
        }
        let mut changed = true;
        while changed {
            changed = false;
            for task in &tasks {
                if retired.contains(&task.id) {
                    continue;
                }
                if task
                    .parent
                    .as_ref()
                    .is_some_and(|parent| retired.contains(parent))
                {
                    retired.insert(task.id.clone());
                    changed = true;
                }
            }
        }
        for task in &mut tasks {
            if retired.contains(&task.id) {
                task.status = TaskStatus::Retired;
                task.updated_at = at;
            }
        }
    }

    // Rebuild lookup/index after retirement and enforce group constraints.
    let lookup: HashMap<String, Task> = tasks
        .iter()
        .map(|task| (task.id.clone(), task.clone()))
        .collect();
    let patch_ids: HashSet<&str> = patches.iter().map(|patch| patch.id.as_str()).collect();
    for index in 0..tasks.len() {
        let task = tasks[index].clone();
        if task.status == TaskStatus::Retired {
            continue;
        }
        if task.parent.as_ref().is_some_and(|parent| {
            lookup
                .get(parent)
                .is_some_and(|parent| parent.status == TaskStatus::Retired)
        }) {
            return Err(TimelineError::new(
                "Retire the subtree or move its children",
            ));
        }
        let has_live_children = tasks.iter().any(|child| {
            child.parent.as_deref() == Some(task.id.as_str()) && child.status != TaskStatus::Retired
        });
        if !has_live_children {
            continue;
        }
        if patch_ids.contains(task.id.as_str()) {
            let patch = patches
                .iter()
                .find(|patch| patch.id == task.id)
                .expect("patch id membership");
            if patch.done.is_some() || patch.remaining.is_some() || patch.status.is_some() {
                return Err(TimelineError::new(format!(
                    "Group {} derives progress and status from children. Keep the group; retry with state changes only on its leaves.",
                    task.id,
                )));
            }
        }
        tasks[index].done = [0.0, 1.0];
        tasks[index].remaining = None;
    }

    let measures = measure_all(&tasks, false);
    Ok(tasks
        .into_iter()
        .map(|mut task| {
            if let Some(measure) = measures.get(&Some(task.id.clone())) {
                if measure.status != task.status {
                    task.status = measure.status;
                }
            }
            task
        })
        .collect())
}

fn utf16_prefix(value: &str, limit: usize) -> String {
    let mut units = 0usize;
    let mut end = value.len();
    for (index, character) in value.char_indices() {
        let width = character.len_utf16();
        if units + width > limit {
            end = index;
            break;
        }
        units += width;
        if units == limit {
            end = index + character.len_utf8();
            break;
        }
    }
    value[..end].to_owned()
}

fn revision_snapshot(task: &Task, measure: Option<&Measure>) -> (TaskStatus, f64, TaskRevision) {
    let status = if task.status == TaskStatus::Retired {
        TaskStatus::Retired
    } else {
        measure.map_or(task.status, |measure| measure.status)
    };
    let progress = measure.map_or_else(|| task.done[0] / task.done[1], |measure| measure.progress);
    (
        status,
        progress,
        TaskRevision {
            parent: task.parent.clone(),
            title: task.title.clone(),
            description: task.description.clone(),
            status,
            progress,
            previous_progress: None,
            done: task.done,
            weight: task.time_share,
            note: task.note.clone(),
            details: String::new(),
            priority: task.priority,
            at: 0.0,
        },
    )
}

/// Capture semantic edits, including derived group progress, in the same durable write.
pub fn record_task_history(previous: &[Task], tasks: &[Task], at: f64) -> Vec<Task> {
    let before: HashMap<&str, &Task> = previous
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    let old_measures = measure_all(previous, false);
    let measures = measure_all(tasks, false);
    tasks
        .iter()
        .map(|task| {
            let old = before.get(task.id.as_str()).copied();
            let (_, _, current) = revision_snapshot(task, measures.get(&Some(task.id.clone())));
            let prior =
                old.map(|old| revision_snapshot(old, old_measures.get(&Some(old.id.clone()))).2);
            let mut history = old.map_or_else(|| task.history.clone(), |old| old.history.clone());
            let details_changed = task.details != old.map_or("", |old| old.details.as_str());
            let semantic_changed = prior.as_ref().is_none_or(|prior| {
                prior.parent != current.parent
                    || prior.title != current.title
                    || prior.description != current.description
                    || prior.status != current.status
                    || prior.progress != current.progress
                    || prior.done != current.done
                    || prior.weight != current.weight
                    || prior.note != current.note
                    || prior.priority != current.priority
            });
            if details_changed || semantic_changed {
                history.push(TaskRevision {
                    details: if details_changed {
                        utf16_prefix(&task.details, 400)
                    } else {
                        String::new()
                    },
                    at,
                    previous_progress: prior.map(|prior| prior.progress),
                    ..current
                });
            }
            Task {
                history,
                ..task.clone()
            }
        })
        .collect()
}

/// User priority applies to a subtree; an explicit child priority overrides its parent.
pub fn priorities_of(tasks: &[Task]) -> HashMap<String, Option<Priority>> {
    let by_id: HashMap<&str, &Task> = tasks.iter().map(|task| (task.id.as_str(), task)).collect();
    fn visit(
        task: &Task,
        by_id: &HashMap<&str, &Task>,
        result: &mut HashMap<String, Option<Priority>>,
        visiting: &mut HashSet<String>,
    ) -> Option<Priority> {
        if let Some(value) = result.get(&task.id) {
            return *value;
        }
        if !visiting.insert(task.id.clone()) {
            return task.priority;
        }
        let value = task.priority.or_else(|| {
            task.parent
                .as_deref()
                .and_then(|parent| by_id.get(parent))
                .and_then(|parent| visit(parent, by_id, result, visiting))
        });
        visiting.remove(&task.id);
        result.insert(task.id.clone(), value);
        value
    }
    let mut result = HashMap::new();
    let mut visiting = HashSet::new();
    for task in tasks {
        visit(task, &by_id, &mut result, &mut visiting);
    }
    result
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PrioritizedTask {
    pub tree: String,
    pub task: String,
    pub title: String,
    pub priority: Priority,
    pub status: TaskStatus,
}

/// Keep the next-work queue short and exclude completed or deliberately unavailable work.
pub fn prioritized_tasks(trees: &[(String, Vec<Task>)], limit: usize) -> Vec<PrioritizedTask> {
    let mut result = vec![];
    for (tree_id, tasks) in trees {
        let priorities = priorities_of(tasks);
        let parents: HashSet<&str> = tasks
            .iter()
            .filter(|task| task.status != TaskStatus::Retired)
            .filter_map(|task| task.parent.as_deref())
            .collect();
        for task in tasks.iter().filter(|task| {
            !parents.contains(task.id.as_str())
                && matches!(task.status, TaskStatus::Active | TaskStatus::Pending)
        }) {
            if let Some(Some(priority)) = priorities.get(&task.id) {
                result.push(PrioritizedTask {
                    tree: tree_id.clone(),
                    task: task.id.clone(),
                    title: task.title.clone(),
                    priority: *priority,
                    status: task.status,
                });
            }
        }
    }
    result.sort_by_key(|item| item.priority);
    result.truncate(limit);
    result
}

/// Measure each leaf and group once, including the virtual root at `None`.
pub fn measure_all(tasks: &[Task], with_parts: bool) -> HashMap<Option<String>, Measure> {
    let mut children: HashMap<Option<String>, Vec<&Task>> = HashMap::new();
    for task in tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Retired)
    {
        children.entry(task.parent.clone()).or_default().push(task);
    }
    let mut result: HashMap<Option<String>, Measure> = HashMap::new();

    fn visit(
        id: Option<&str>,
        mode: TaskMode,
        children: &HashMap<Option<String>, Vec<&Task>>,
        result: &mut HashMap<Option<String>, Measure>,
        with_parts: bool,
    ) -> Option<Measure> {
        let key = id.map(str::to_owned);
        let rows = children.get(&key)?.clone();
        let mut values = Vec::new();
        for task in rows {
            let mut value = visit(
                Some(task.id.as_str()),
                task.mode,
                children,
                result,
                with_parts,
            )
            .unwrap_or_else(|| {
                let progress = if task.status == TaskStatus::Done {
                    1.0
                } else {
                    task.done[0] / task.done[1]
                };
                Measure {
                    progress,
                    remaining: if task.status == TaskStatus::Done {
                        Some(0.0)
                    } else {
                        task.remaining
                    },
                    status: task.status,
                    parts: None,
                }
            });
            if with_parts && value.parts.is_none() {
                let mut parts = ProgressParts::default();
                parts.done.fraction = value.progress;
                let remainder = remainder_state(value.status);
                parts.get_mut(remainder).fraction = 1.0 - value.progress;
                let part_state = if value.status == TaskStatus::Done {
                    "done"
                } else {
                    remainder
                };
                let part = parts.get_mut(part_state);
                part.leaves = 1;
                part.titles = vec![task.title.clone()];
                value.parts = Some(parts);
            }
            result.insert(Some(task.id.clone()), value.clone());
            values.push((task, value));
        }
        let largest = values
            .iter()
            .map(|(task, _)| task.time_share)
            .fold(0.0_f64, f64::max);
        if largest <= 0.0 {
            return None;
        }
        let total: f64 = values
            .iter()
            .map(|(task, _)| task.time_share / largest)
            .sum();
        let states: Vec<TaskStatus> = values.iter().map(|(_, value)| value.status).collect();
        let status = if states.iter().all(|state| *state == TaskStatus::Done) {
            TaskStatus::Done
        } else if states.contains(&TaskStatus::Active) {
            TaskStatus::Active
        } else if states.contains(&TaskStatus::Blocked) {
            TaskStatus::Blocked
        } else if states.contains(&TaskStatus::Paused) {
            TaskStatus::Paused
        } else {
            TaskStatus::Pending
        };
        let durations: Vec<f64> = values
            .iter()
            .map(|(_, value)| value.remaining.unwrap_or(0.0))
            .collect();
        let unknown_remaining = values.iter().any(|(_, value)| value.remaining.is_none());
        let progress = if status == TaskStatus::Done {
            1.0
        } else {
            (values
                .iter()
                .map(|(task, item)| (task.time_share / largest) * item.progress)
                .sum::<f64>()
                / total)
                .min(0.9999)
        };
        let mut measure = Measure {
            progress,
            remaining: if unknown_remaining {
                None
            } else if mode == TaskMode::Parallel {
                Some(durations.iter().copied().fold(0.0, f64::max))
            } else {
                Some(durations.iter().sum())
            },
            status,
            parts: None,
        };
        if with_parts {
            let mut parts = ProgressParts::default();
            for (task, item) in &values {
                if let Some(child_parts) = &item.parts {
                    for state in PROGRESS_STATES {
                        let child = child_parts.get(state);
                        let part = parts.get_mut(state);
                        part.fraction += (task.time_share / largest / total) * child.fraction;
                        part.leaves += child.leaves;
                        let remaining_slots = 6usize.saturating_sub(part.titles.len());
                        part.titles
                            .extend(child.titles.iter().take(remaining_slots).cloned());
                    }
                }
            }
            parts.done.fraction = measure.progress;
            let rest = parts.active.fraction + parts.pending.fraction + parts.blocked.fraction;
            for state in ["active", "pending", "blocked"] {
                let fraction = parts.get(state).fraction;
                parts.get_mut(state).fraction = if rest == 0.0 {
                    0.0
                } else {
                    fraction / rest * (1.0 - measure.progress)
                };
            }
            if rest == 0.0 {
                let state = remainder_state(measure.status);
                parts.get_mut(state).fraction = 1.0 - measure.progress;
            }
            measure.parts = Some(parts);
        }
        result.insert(key, measure.clone());
        Some(measure)
    }

    visit(None, TaskMode::Serial, &children, &mut result, with_parts);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(id: &str, title: &str) -> TaskPatch {
        TaskPatch {
            id: id.into(),
            title: Some(title.into()),
            ..Default::default()
        }
    }

    #[test]
    fn infers_completion_and_rejects_conflicting_patches_atomically() {
        let group = patch("group", "Group");
        let mut middle = patch("middle", "Middle");
        middle.parent = Some(Some("group".into()));
        let mut leaf = patch("leaf", "Leaf");
        leaf.parent = Some(Some("middle".into()));
        leaf.done = Some([2.0, 2.0]);
        let other = patch("other", "Other");
        let tasks =
            patch_tasks(&[], &[group, middle, leaf, other], 1.0, 4, "edit").expect("valid tree");
        assert_eq!(
            tasks.iter().find(|task| task.id == "leaf").unwrap().status,
            TaskStatus::Done
        );
        assert_eq!(tasks[0].status, TaskStatus::Done);
        let before = tasks.clone();
        let mut bad = patch("leaf", "Leaf");
        bad.title = None;
        bad.status = Some(TaskStatus::Pending);
        bad.note = Some("Reopened.".into());
        assert!(
            patch_tasks(&tasks, &[bad], 2.0, 4, "edit")
                .expect_err("pending cannot keep units")
                .to_string()
                .contains("Pending tasks")
        );
        assert_eq!(tasks, before);
    }

    #[test]
    fn partitions_nested_relative_weights_and_counts_leaves() {
        let mut group = patch("group", "Group");
        group.time_share = Some(4.0);
        let mut done = patch("done", "Done");
        done.parent = Some(Some("group".into()));
        done.status = Some(TaskStatus::Done);
        done.time_share = Some(1.0);
        let mut active = patch("active", "Active");
        active.parent = Some(Some("group".into()));
        active.done = Some([1.0, 2.0]);
        active.time_share = Some(3.0);
        let mut blocked = patch("blocked", "Blocked");
        blocked.status = Some(TaskStatus::Blocked);
        blocked.done = Some([1.0, 4.0]);
        blocked.time_share = Some(2.0);
        blocked.note = Some("Waiting.".into());
        let mut paused = patch("paused", "Paused");
        paused.status = Some(TaskStatus::Paused);
        paused.done = Some([1.0, 2.0]);
        paused.note = Some("User request.".into());
        let pending = patch("pending", "Pending");
        let mut retired = patch("retired", "Retired");
        retired.status = Some(TaskStatus::Retired);
        retired.note = Some("Removed.".into());
        retired.time_share = Some(100.0);
        let tasks = patch_tasks(
            &[],
            &[group, done, active, blocked, paused, pending, retired],
            1000.0,
            20,
            "edit",
        )
        .expect("valid weighted tree");
        let measured = measure_all(&tasks, true);
        let overall = measured.get(&None).expect("root measure");
        assert_eq!(overall.progress, 0.4375);
        let parts = overall.parts.as_ref().expect("parts");
        assert_eq!(parts.done.fraction, 0.4375);
        assert_eq!(parts.active.fraction, 0.1875);
        assert_eq!(parts.pending.leaves, 2);
        assert_eq!(parts.pending.titles, vec!["Paused", "Pending"]);
        assert_eq!(parts.blocked.titles, vec!["Blocked"]);
        assert!(
            measure_all(&tasks, false)
                .get(&None)
                .expect("root")
                .parts
                .is_none()
        );
    }

    #[test]
    fn splitting_a_task_preserves_sibling_share() {
        let mut digitize = patch("digitize", "Digitize records");
        digitize.time_share = Some(3.0);
        let mut publish = patch("publish", "Publish index");
        publish.status = Some(TaskStatus::Done);
        let plan = patch_tasks(&[], &[digitize, publish], 1.0, 10, "edit").expect("plan");
        let mut rows = vec![];
        for (id, weight) in [
            ("prepare", 1.0),
            ("scan", 2.0),
            ("extract", 4.0),
            ("check", 1.0),
        ] {
            let mut row = patch(id, id);
            row.parent = Some(Some("digitize".into()));
            row.time_share = Some(weight);
            rows.push(row);
        }
        let split = patch_tasks(&plan, &rows, 2.0, 10, "edit").expect("split");
        assert_eq!(measure_all(&plan, false).get(&None).unwrap().progress, 0.25);
        assert_eq!(
            measure_all(&split, false).get(&None).unwrap().progress,
            0.25
        );
    }

    #[test]
    fn former_leaf_group_tracks_derived_child_status() {
        let mut leaf = patch("group", "Review");
        leaf.status = Some(TaskStatus::Done);
        let leaf = patch_tasks(&[], &[leaf], 1000.0, 20, "edit").expect("leaf");
        let mut child = patch("child", "Check");
        child.parent = Some(Some("group".into()));
        let group = patch_tasks(&leaf, &[child], 2000.0, 20, "edit").expect("group");
        assert_eq!(
            group.iter().find(|task| task.id == "group").unwrap().status,
            TaskStatus::Pending
        );
        let mut done = patch("child", "Check");
        done.title = None;
        done.status = Some(TaskStatus::Done);
        done.note = Some("Verified.".into());
        let finished = patch_tasks(&group, &[done], 3000.0, 20, "edit").expect("done");
        assert_eq!(
            finished
                .iter()
                .find(|task| task.id == "group")
                .unwrap()
                .status,
            TaskStatus::Done
        );
    }

    #[test]
    fn new_task_with_empty_details_does_not_invent_history() {
        let row = patch("a", "A");
        let tasks = patch_tasks(&[], &[row], 1.0, 2, "edit").expect("task");
        let recorded = record_task_history(&[], &tasks, 1.0);
        assert_eq!(recorded[0].history.len(), 1);
        assert_eq!(recorded[0].history[0].details, "");
        let unchanged = record_task_history(&recorded, &recorded, 2.0);
        assert_eq!(unchanged[0].history.len(), 1);
    }

    #[test]
    fn whitespace_note_is_not_a_reason() {
        let mut row = patch("blocked", "Blocked");
        row.status = Some(TaskStatus::Blocked);
        row.note = Some("   ".into());
        assert!(
            patch_tasks(&[], &[row], 1.0, 2, "edit")
                .expect_err("whitespace is not a reason")
                .to_string()
                .contains("needs a reason")
        );
    }
}
