//! Model-facing Timeline tool operations.
//!
//! Cordis registration and tool-card presentation are integration concerns. These methods
//! implement the exact validation, idempotency, atomic patch, durable write, and JSON result
//! behavior of `timeline_tree`, `timeline_tasks`, `timeline_pull`, `timeline_read`, and
//! `timeline_reply` against the storage facade.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::u053b::*;
use super::storage::TimelineStore;

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

#[derive(Debug)]
pub struct TimelineToolRuntime<'a> {
    pub storage: &'a mut TimelineStore,
    pub config: &'a Config,
}

impl<'a> TimelineToolRuntime<'a> {
    pub fn new(storage: &'a mut TimelineStore, config: &'a Config) -> Self {
        Self { storage, config }
    }

    /// Start/select a tree. The host assigns start IDs from the tool-call identity so a
    /// retried call acknowledges the first write instead of creating duplicates.
    pub fn timeline_tree(
        &mut self,
        call_id: &str,
        action: &str,
        id: Option<&str>,
        title: Option<&str>,
        description: Option<&str>,
    ) -> TimelineResult<Value> {
        match action {
            "start" => {
                if id.is_some_and(|id| !id.trim().is_empty()) {
                    return Err(TimelineError::new("The host assigns new tree IDs"));
                }
                let title = title
                    .ok_or_else(|| TimelineError::invalid_argument("title is required"))?
                    .trim();
                if title.is_empty() || title.len() > 120 {
                    return Err(TimelineError::invalid_argument(
                        "title must be 1–120 characters",
                    ));
                }
                let description = description.unwrap_or("").trim();
                if description.len() > 320 {
                    return Err(TimelineError::invalid_argument(
                        "description must be at most 320 characters",
                    ));
                }
                let tree_id = new_id("tree", &sha256(call_id));
                self.storage.append_if_changed(|state| {
                    if state.calls.iter().any(|call| call.id == call_id) {
                        return Ok(None);
                    }
                    if state.view.trees.iter().any(|tree| tree.id == tree_id) {
                        return Ok(None);
                    }
                    if state.view.trees.len() >= self.config.max_trees {
                        return Err(TimelineError::new(format!(
                            "At most {} task trees",
                            self.config.max_trees
                        )));
                    }
                    Ok(Some(TimelineRecord::Tree(TreeRecord {
                        version: 1,
                        session_id: state.session_id.clone(),
                        call_id: call_id.into(),
                        tree: Tree {
                            id: tree_id.clone(),
                            title: title.into(),
                            description: description.into(),
                            tasks: vec![],
                            created_at: now(),
                            last_task_update: None,
                        },
                        receipt: None,
                    })))
                })?;
            }
            "select" => {
                if title.is_some() || description.is_some() {
                    return Err(TimelineError::new("Select accepts only an ID"));
                }
                let tree_id =
                    id.ok_or_else(|| TimelineError::invalid_argument("id is required"))?;
                self.storage.append_if_changed(|state| {
                    if state.calls.iter().any(|call| call.id == call_id) {
                        return Ok(None);
                    }
                    if !state.view.trees.iter().any(|tree| tree.id == tree_id) {
                        return Err(TimelineError::new("Unknown task tree"));
                    }
                    Ok(Some(TimelineRecord::Select(SelectionRecord {
                        version: 1,
                        session_id: state.session_id.clone(),
                        call_id: call_id.into(),
                        tree_id: tree_id.into(),
                    })))
                })?;
            }
            _ => {
                return Err(TimelineError::invalid_argument(
                    "action must be start or select",
                ));
            }
        }
        Ok(tree_listing(self.storage.state()))
    }

    /// Atomically patch a tree. The write also selects that tree, exactly as the model tool does.
    pub fn timeline_tasks(
        &mut self,
        call_id: &str,
        tree: Option<&str>,
        patches: &[TaskPatch],
    ) -> TimelineResult<Value> {
        let requested = tree.map(str::to_owned);
        let mut edited = None;
        let mut receipt = None;
        self.storage.append_if_changed(|state| {
            if let Some(previous) = state.calls.iter().find(|call| call.id == call_id) {
                edited = Some(previous.tree.clone());
                receipt = previous.receipt.clone();
                return Ok(None);
            }
            let id = requested
                .clone()
                .or_else(|| state.view.active_tree_id.clone())
                .ok_or_else(|| TimelineError::new("Start a tree with timeline_tree first"))?;
            let current = state
                .view
                .trees
                .iter()
                .find(|item| item.id == id)
                .cloned()
                .ok_or_else(|| {
                    TimelineError::new(if requested.is_none() {
                        "Start a tree with timeline_tree first"
                    } else {
                        "Unknown task tree"
                    })
                })?;
            let at = now();
            let tasks = patch_tasks(&current.tasks, patches, at, self.config.max_tasks, "edit")?;
            receipt = task_receipt(&current, &tasks, patches, at);
            edited = Some(current.id.clone());
            Ok(Some(TimelineRecord::Tree(TreeRecord {
                version: 1,
                session_id: state.session_id.clone(),
                call_id: call_id.into(),
                tree: Tree {
                    tasks: tasks
                        .iter()
                        .map(|task| Task {
                            history: vec![],
                            ..task.clone()
                        })
                        .collect(),
                    last_task_update: receipt.as_ref().map(|_| at),
                    ..current
                },
                receipt: receipt.clone(),
            })))
        })?;
        let trees = &self.storage.state().view.trees;
        let current = edited
            .as_ref()
            .and_then(|edited| trees.iter().find(|item| item.id == *edited));
        let progress = current.and_then(|tree| measure_all(&tree.tasks, false).get(&None).cloned());
        let priority_rows = prioritized_tasks(
            &trees
                .iter()
                .map(|tree| (tree.id.clone(), tree.tasks.clone()))
                .collect::<Vec<_>>(),
            12,
        );
        Ok(serde_json::json!({
            "receipt": receipt,
            "content": serde_json::to_string(&serde_json::json!({
                "tree": edited,
                "progress": progress.map(|measure| serde_json::json!({"progress": measure.progress, "status": measure.status})),
                "priorities": priority_rows,
            })).unwrap_or_else(|_| "{}".into()),
        }))
    }

    /// Check remaining work before closing a goal.
    pub fn timeline_pull(&self, tree: Option<&str>, limit: Option<usize>) -> TimelineResult<Value> {
        let view = &self.storage.state().view;
        let id = tree
            .map(str::to_owned)
            .or_else(|| view.active_tree_id.clone());
        let current = id
            .as_ref()
            .and_then(|id| view.trees.iter().find(|item| item.id == *id));
        if tree.is_some() && current.is_none() {
            return Err(TimelineError::new("Unknown task tree"));
        }
        let limit = limit.unwrap_or_else(|| self.config.max_tasks.min(12));
        if limit == 0 || limit > self.config.max_tasks {
            return Err(TimelineError::invalid_argument("limit out of range"));
        }
        let readable = current.map(readable_tree);
        let leaves: Vec<ReadableTask> = readable.as_ref().map_or_else(Vec::new, |tree| {
            tree.tasks
                .iter()
                .filter(|task| task.kind == "leaf" && task.status != TaskStatus::Retired)
                .cloned()
                .collect()
        });
        let mut counts =
            serde_json::json!({"active":0,"pending":0,"blocked":0,"paused":0,"done":0});
        for task in &leaves {
            let key = task.status.as_str();
            counts[key] = Value::from(counts.get(key).and_then(Value::as_u64).unwrap_or(0) + 1);
        }
        let work: Vec<_> = leaves
            .iter()
            .filter(|task| matches!(task.status, TaskStatus::Active | TaskStatus::Pending))
            .cloned()
            .collect();
        let blocked: Vec<_> = leaves
            .iter()
            .filter(|task| task.status == TaskStatus::Blocked)
            .cloned()
            .collect();
        let mut candidates = if work.is_empty() {
            blocked.clone()
        } else {
            work.clone()
        };
        candidates.sort_by(|a, b| {
            priority_rank(a.effective_priority)
                .cmp(&priority_rank(b.effective_priority))
                .then((b.status == TaskStatus::Active).cmp(&(a.status == TaskStatus::Active)))
        });
        let next = if !work.is_empty() {
            "work"
        } else if !blocked.is_empty() {
            "recheck-blocked"
        } else if leaves.iter().any(|task| task.status == TaskStatus::Paused) {
            "paused"
        } else if !leaves.is_empty() {
            "done"
        } else {
            "plan"
        };
        let total = candidates.len();
        let tasks: Vec<Value> = candidates.iter().take(limit).map(|task| serde_json::json!({
            "id": task.id, "parent": task.parent, "title": task.title, "status": task.status,
            "done": task.done, "note": task.note, "priority": task.effective_priority,
        })).collect();
        let mut result = serde_json::json!({
            "tree": readable.as_ref().map(|tree| serde_json::json!({"id": tree.id, "title": tree.title, "progress": tree.progress})),
            "next": next,
            "counts": counts,
            "tasks": tasks,
            "total": total,
            "hasMore": total > limit,
        });
        if let Some(error) = &view.error {
            result["error"] = Value::String(error.clone());
        }
        Ok(result)
    }

    /// Read the selected plan, a report, a discussion, or filtered leaves.
    pub fn timeline_read(&self, args: TimelineReadArgs) -> TimelineResult<Value> {
        let view = &self.storage.state().view;
        if args.annotation.is_some() || args.report.is_some() {
            if args.tree.is_some()
                || args.task.is_some()
                || args.status.is_some()
                || args.limit.is_some()
                || (args.annotation.is_some() && args.report.is_some())
            {
                return Err(TimelineError::new(
                    "Read one report or annotation without other filters",
                ));
            }
            if let Some(id) = args.annotation {
                let annotation = view
                    .annotations
                    .iter()
                    .find(|annotation| annotation.id == id)
                    .ok_or_else(|| TimelineError::new("Unknown user annotation"))?;
                let context = annotation_context_for_read(view, annotation);
                return Ok(serde_json::json!({"annotation": annotation, "context": context}));
            }
            let id = args.report.expect("report branch checked");
            let report = view
                .reports
                .iter()
                .find(|report| report.id == id)
                .ok_or_else(|| TimelineError::new("Unknown Timeline report"))?;
            let annotations: Vec<&Annotation> = view
                .annotations
                .iter()
                .filter(|annotation| match &annotation.target {
                    AnnotationTarget::Report { report: target } => target == &report.id,
                    _ => false,
                })
                .collect();
            return Ok(serde_json::json!({"report": report, "annotations": annotations}));
        }
        let tree = view
            .trees
            .iter()
            .find(|item| Some(&item.id) == args.tree.as_ref().or(view.active_tree_id.as_ref()));
        if args.tree.is_some() && tree.is_none() {
            return Err(TimelineError::new("Unknown task tree"));
        }
        let readable = tree.map(readable_tree);
        if args.status.is_some() || args.limit.is_some() {
            if args.task.is_some() {
                return Err(TimelineError::new("Use either task or a status query"));
            }
            let status = args.status.unwrap_or_else(|| "unfinished".into());
            let limit = args.limit.unwrap_or(12);
            if limit == 0 || limit > 50 {
                return Err(TimelineError::invalid_argument("limit out of range"));
            }
            let mut tasks: Vec<ReadableTask> = readable.as_ref().map_or_else(Vec::new, |tree| {
                tree.tasks
                    .iter()
                    .filter(|task| {
                        task.kind == "leaf"
                            && if status == "unfinished" {
                                !matches!(task.status, TaskStatus::Done | TaskStatus::Retired)
                            } else {
                                task.status.as_str() == status
                            }
                    })
                    .cloned()
                    .collect()
            });
            tasks.sort_by_key(|task| priority_rank(task.effective_priority));
            let total = tasks.len();
            let rows: Vec<Value> = tasks.iter().take(limit).map(|task| {
                let open_annotations = tree.map_or(0, |tree| view.annotations.iter().filter(|annotation| {
                    annotation.reply.is_none() && matches!(&annotation.target, AnnotationTarget::Task { tree: target_tree, task: target_task }
                        if target_tree == &tree.id && target_task == &task.id)
                }).count());
                serde_json::json!({
                    "id": task.id, "parent": task.parent, "title": task.title, "status": task.status,
                    "done": task.done, "note": task.note, "priority": task.priority,
                    "effectivePriority": task.effective_priority, "openAnnotations": open_annotations,
                })
            }).collect();
            return Ok(serde_json::json!({
                "tree": readable.as_ref().map(|tree| serde_json::json!({"id": tree.id, "title": tree.title, "progress": tree.progress})),
                "tasks": rows, "total": total, "hasMore": total > limit,
            }));
        }
        let task = args.task.as_ref().and_then(|id| {
            readable
                .as_ref()
                .and_then(|tree| tree.tasks.iter().find(|task| task.id == *id))
        });
        if args.task.is_some() && task.is_none() {
            return Err(TimelineError::new("Unknown task"));
        }
        let annotations: Vec<&Annotation> = view
            .annotations
            .iter()
            .filter(|annotation| {
                let Some(tree) = tree else {
                    return false;
                };
                match &annotation.target {
                    AnnotationTarget::Tree { tree: target_tree } => {
                        target_tree == &tree.id && args.task.is_none()
                    }
                    AnnotationTarget::Task {
                        tree: target_tree,
                        task: target_task,
                    } => {
                        target_tree == &tree.id
                            && args.task.as_ref().is_none_or(|task| target_task == task)
                    }
                    AnnotationTarget::Report { .. } => false,
                }
            })
            .collect();
        Ok(serde_json::json!({
            "tree": if task.is_some() {
                tree.map(|tree| serde_json::json!({"id": tree.id, "title": tree.title, "progress": readable.as_ref().and_then(|row| row.progress.clone())}))
            } else { readable.as_ref().map(|tree| serde_json::to_value(tree).unwrap_or(Value::Null)) },
            "task": task,
            "trees": view.trees.iter().map(|tree| serde_json::json!({"id": tree.id, "title": tree.title})).collect::<Vec<_>>(),
            "reports": {"total": view.reports.len(), "recent": view.reports.iter().rev().take(3).rev().collect::<Vec<_>>()},
            "annotations": annotations,
            "error": view.error,
        }))
    }

    /// Save one immutable reply after addressing a discussion.
    pub fn timeline_reply(&mut self, id: &str, text: &str) -> TimelineResult<Value> {
        if text.trim().is_empty() || text.len() > 4000 {
            return Err(TimelineError::invalid_argument(
                "text must be 1–4000 characters",
            ));
        }
        self.storage.append_if_changed(|state| {
            let annotation = state
                .view
                .annotations
                .iter()
                .find(|annotation| annotation.id == id)
                .ok_or_else(|| TimelineError::new("Unknown user annotation"))?;
            if let Some(reply) = &annotation.reply {
                if reply.text != text {
                    return Err(TimelineError::new(
                        "A saved annotation reply cannot be replaced",
                    ));
                }
                return Ok(None);
            }
            Ok(Some(TimelineRecord::Reply(ReplyRecord {
                version: 1,
                session_id: state.session_id.clone(),
                id: id.into(),
                text: text.into(),
                created_at: now(),
            })))
        })?;
        let annotation = self
            .storage
            .state()
            .view
            .annotations
            .iter()
            .find(|item| item.id == id);
        if annotation.is_some_and(|annotation| annotation.control.is_none()) {
            Ok(serde_json::json!({"annotation": id, "resolved": true}))
        } else {
            Ok(serde_json::json!({
                "annotation": id,
                "replied": true,
                "planState": annotation.and_then(|annotation| annotation.control.as_ref()).and_then(|control| control.outcome.as_ref()).map_or("unconfirmed", |outcome| match outcome.status {
                    ControlOutcomeStatus::Applied => "applied", ControlOutcomeStatus::Completed => "completed",
                    ControlOutcomeStatus::Unavailable => "unavailable", ControlOutcomeStatus::Answered => "answered",
                    ControlOutcomeStatus::Superseded => "superseded",
                }),
            }))
        }
    }
}

fn tree_listing(state: &TimelineState) -> Value {
    serde_json::json!({
        "content": serde_json::to_string(&serde_json::json!({
            "activeTree": state.view.active_tree_id,
            "trees": state.view.trees.iter().map(|tree| serde_json::json!({"id": tree.id, "title": tree.title})).collect::<Vec<_>>(),
        })).unwrap_or_else(|_| "{}".into()),
    })
}

fn priority_rank(priority: Option<Priority>) -> u8 {
    priority.map_or(4, |priority| match priority {
        Priority::P0 => 0,
        Priority::P1 => 1,
        Priority::P2 => 2,
        Priority::P3 => 3,
    })
}

#[derive(Debug, Clone, Default)]
pub struct TimelineReadArgs {
    pub tree: Option<String>,
    pub task: Option<String>,
    pub report: Option<String>,
    pub annotation: Option<String>,
    pub status: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReadableProgress {
    pub progress: f64,
    pub status: TaskStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadableTask {
    pub id: String,
    pub parent: Option<String>,
    pub title: String,
    pub description: String,
    pub note: String,
    pub details: String,
    pub weight: f64,
    pub priority: Option<Priority>,
    pub effective_priority: Option<Priority>,
    pub kind: &'static str,
    pub status: TaskStatus,
    pub progress: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReadableTree {
    pub id: String,
    pub title: String,
    pub description: String,
    pub progress: Option<ReadableProgress>,
    pub tasks: Vec<ReadableTask>,
}

/// Derived group metrics replace internal leaf placeholders in model-facing output.
pub fn readable_tree(tree: &Tree) -> ReadableTree {
    let measures = measure_all(&tree.tasks, false);
    let priorities = priorities_of(&tree.tasks);
    let overall = measures.get(&None);
    ReadableTree {
        id: tree.id.clone(),
        title: tree.title.clone(),
        description: tree.description.clone(),
        progress: overall.map(|measure| ReadableProgress {
            progress: measure.progress,
            status: measure.status,
        }),
        tasks: tree
            .tasks
            .iter()
            .map(|task| {
                let group = tree.tasks.iter().any(|child| {
                    child.parent.as_deref() == Some(task.id.as_str())
                        && child.status != TaskStatus::Retired
                });
                let measure = measures.get(&Some(task.id.clone()));
                ReadableTask {
                    id: task.id.clone(),
                    parent: task.parent.clone(),
                    title: task.title.clone(),
                    description: task.description.clone(),
                    note: task.note.clone(),
                    details: task.details.clone(),
                    weight: task.time_share,
                    priority: task.priority,
                    effective_priority: priorities.get(&task.id).copied().flatten(),
                    kind: if group { "group" } else { "leaf" },
                    status: measure.map_or(task.status, |measure| measure.status),
                    progress: measure.map_or_else(
                        || {
                            if task.status == TaskStatus::Done {
                                1.0
                            } else {
                                task.done[0] / task.done[1]
                            }
                        },
                        |measure| measure.progress,
                    ),
                    done: (!group).then_some(task.done),
                }
            })
            .collect(),
    }
}

fn annotation_context_for_read(view: &TimelineView, annotation: &Annotation) -> Value {
    match &annotation.target {
        AnnotationTarget::Report { report } => view
            .reports
            .iter()
            .find(|row| row.id == *report)
            .map(|report| serde_json::to_value(report).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        AnnotationTarget::Tree { tree } => view
            .trees
            .iter()
            .find(|row| row.id == *tree)
            .map(|tree| serde_json::to_value(readable_tree(tree)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        AnnotationTarget::Task { tree, task } => view
            .trees
            .iter()
            .find(|row| row.id == *tree)
            .and_then(|tree| {
                readable_tree(tree)
                    .tasks
                    .into_iter()
                    .find(|row| row.id == *task)
            })
            .map(|task| serde_json::to_value(task).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
    }
}
