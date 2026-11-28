//! Session-scoped Timeline storage.
//!
//! The production TypeScript service serializes writes per Session, validates the record
//! through the same projection used by replay, appends it as an ignorable Session record,
//! then flushes the durable log. The migration does not own the core Session crate, so this
//! unit exposes the same semantics over a narrow storage facade: callers supply the live
//! session identity and receive deterministic in-order records suitable for that adapter.

use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::super::u053b::*;

fn sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A committed Timeline mutation in exact Session-record form.
#[derive(Debug, Clone, PartialEq)]
pub struct CommittedTimelineRecord {
    pub type_name: &'static str,
    pub record: TimelineRecord,
    pub json: serde_json::Value,
}

/// Event-sourced Timeline state for one Session.
#[derive(Debug, Clone)]
pub struct TimelineStore {
    state: TimelineState,
    records: Vec<CommittedTimelineRecord>,
    closed: bool,
    unflushed: Option<bool>,
    config: Config,
}

impl TimelineStore {
    pub fn new(session_id: impl Into<String>, created_at: f64, config: Config) -> Self {
        Self {
            state: TimelineState::new(session_id, created_at, 0, false),
            records: vec![],
            closed: false,
            unflushed: None,
            config,
        }
    }

    pub fn recover(
        state: TimelineState,
        records: Vec<CommittedTimelineRecord>,
        config: Config,
    ) -> Self {
        Self {
            state,
            records,
            closed: false,
            unflushed: None,
            config,
        }
    }

    pub fn close(&mut self) {
        self.closed = true;
    }
    pub fn state(&self) -> &TimelineState {
        &self.state
    }
    pub fn view(&self) -> &TimelineView {
        &self.state.view
    }
    pub fn records(&self) -> &[CommittedTimelineRecord] {
        &self.records
    }
    pub fn needs_flush(&self) -> bool {
        self.unflushed.is_some()
    }
    pub fn urgent_priority_pending(&self) -> bool {
        self.unflushed == Some(true)
    }

    /// Mark the current write boundary durable. Returns whether a priority-urgent
    /// notification must be emitted after this commit point.
    pub fn mark_flushed(&mut self) -> bool {
        let urgent = self.unflushed.take().unwrap_or(false);
        urgent
    }

    /// Validate and commit one typed record through the replay reducer.
    pub fn append(&mut self, record: TimelineRecord) -> TimelineResult<bool> {
        if self.closed {
            return Err(TimelineError::persistence("Timeline storage is closed"));
        }
        if record.session_id() != self.state.session_id {
            return Err(TimelineError::new(
                "Timeline update belongs to another session",
            ));
        }
        if matches!(record, TimelineRecord::Annotation(_))
            && self.state.view.annotations.len() >= MAX_ANNOTATIONS
        {
            return Err(TimelineError::new(format!(
                "Timeline can hold up to {MAX_ANNOTATIONS} discussions per Session"
            )));
        }
        if let TimelineRecord::Import(import) = &record {
            if self.state.view.annotations.len() + import.annotations.len() > MAX_ANNOTATIONS {
                return Err(TimelineError::new(format!(
                    "Timeline can hold up to {MAX_ANNOTATIONS} discussions per Session"
                )));
            }
        }
        // Log data crosses the same JSON boundary as the model transport.
        let json = record
            .to_data_json()
            .map_err(|error| TimelineError::new(error.to_string()))?;
        if matches!(record, TimelineRecord::Tree(_)) {
            if serde_json::to_string(&json)
                .map_err(|error| TimelineError::new(error.to_string()))?
                .len()
                > CHECKPOINT_BYTES
            {
                return Err(TimelineError::new(
                    "Task tree updates can save up to 2 MiB. Shorten task details or split work across trees.",
                ));
            }
        }
        let type_name = record.type_name();
        let parsed = parse_record(type_name, json.clone())
            .map_err(|error| TimelineError::invalid_argument(error.to_string()))?;
        let next = if matches!(parsed, TimelineRecord::Request(_)) {
            self.state.clone()
        } else {
            fold_record(&self.state, &parsed)
        };
        if !matches!(parsed, TimelineRecord::Request(_)) && next == self.state {
            return Err(TimelineError::new("Invalid Timeline update"));
        }
        let urgent =
            self.unflushed == Some(true) || record_enters_or_leaves_p0(&self.state, &next, &parsed);
        self.state = next;
        self.unflushed = Some(urgent);
        self.records.push(CommittedTimelineRecord {
            type_name,
            record: parsed,
            json,
        });
        Ok(true)
    }

    /// Apply a no-op-capable edit and return whether a record was committed.
    pub fn append_if_changed<F>(&mut self, derive: F) -> TimelineResult<bool>
    where
        F: FnOnce(&TimelineState) -> TimelineResult<Option<TimelineRecord>>,
    {
        if self.closed {
            return Err(TimelineError::persistence("Timeline storage is closed"));
        }
        let Some(record) = derive(&self.state)? else {
            return Ok(false);
        };
        self.append(record)
    }

    /// Owner edit admission. Ids are write ids: repeating the same id with the same content
    /// acknowledges the original write; reusing it with different content fails loudly.
    pub fn edit(&mut self, input: UserEdit) -> TimelineResult<UserEditResult> {
        if input.session_id() != self.state.session_id {
            return Err(TimelineError::new(
                "Timeline update belongs to another session",
            ));
        }
        let now = current_millis();
        match input {
            UserEdit::Priority {
                tree,
                task,
                priority,
                ..
            } => {
                let (tree_id, task_id) = (tree.clone(), task.clone());
                self.append_if_changed(|state| {
                    let tree = state.view.trees.iter().find(|row| row.id == tree_id);
                    let task_row =
                        tree.and_then(|tree| tree.tasks.iter().find(|row| row.id == task_id));
                    let Some(task_row) = task_row else {
                        return Err(TimelineError::new("Unknown available Timeline task"));
                    };
                    if task_row.status == TaskStatus::Retired {
                        return Err(TimelineError::new("Unknown available Timeline task"));
                    }
                    if task_row.priority == priority {
                        return Ok(None);
                    }
                    Ok(Some(TimelineRecord::Priority(PriorityRecord {
                        version: 1,
                        session_id: state.session_id.clone(),
                        tree_id,
                        task_id,
                        priority,
                        created_at: current_millis(),
                    })))
                })?;
                Ok(UserEditResult::Priority)
            }
            UserEdit::Annotate {
                target, id, text, ..
            } => {
                let mut saved = None;
                let mut context = serde_json::Value::Null;
                self.append_if_changed(|state| {
                    let existing = state
                        .view
                        .annotations
                        .iter()
                        .find(|annotation| annotation.id == id);
                    if let Some(existing) = existing {
                        if existing.control.is_some()
                            || existing.text != text
                            || existing.target != target
                        {
                            return Err(TimelineError::new(
                                "An annotation identity cannot be reused for different content",
                            ));
                        }
                    }
                    context = annotation_context(state, &target).ok_or_else(|| {
                        TimelineError::new(if matches!(target, AnnotationTarget::Report { .. }) {
                            "Unknown Timeline report"
                        } else {
                            "Unknown available Timeline task"
                        })
                    })?;
                    let annotation = existing.cloned().unwrap_or(Annotation {
                        id: id.clone(),
                        target: target.clone(),
                        text: text.clone(),
                        created_at: now,
                        reply: None,
                        control: None,
                    });
                    annotation.validate()?;
                    saved = Some(annotation.clone());
                    if existing.is_some() {
                        Ok(None)
                    } else {
                        Ok(Some(TimelineRecord::Annotation(AnnotationRecord {
                            version: 1,
                            session_id: state.session_id.clone(),
                            annotation,
                        })))
                    }
                })?;
                let saved = saved
                    .or_else(|| {
                        self.state
                            .view
                            .annotations
                            .iter()
                            .find(|annotation| annotation.id == id)
                            .cloned()
                    })
                    .ok_or_else(|| TimelineError::new("Timeline annotation was not saved"))?;
                Ok(UserEditResult::Annotate {
                    annotation: saved,
                    context,
                })
            }
            UserEdit::Control {
                target,
                id,
                intent,
                text,
                ..
            } => {
                let mut saved = None;
                let mut dispatch = false;
                let mut context = serde_json::Value::Null;
                self.append_if_changed(|state| {
                    let existing = state
                        .view
                        .annotations
                        .iter()
                        .find(|annotation| annotation.id == id);
                    if let Some(existing) = existing {
                        if existing
                            .control
                            .as_ref()
                            .is_none_or(|control| control.action != intent)
                            || existing.text != text
                            || existing.target != AnnotationTarget::from(target.clone())
                        {
                            return Err(TimelineError::new(
                                "A request identity cannot be reused for different content",
                            ));
                        }
                    }
                    let target_annotation = AnnotationTarget::from(target.clone());
                    saved = existing.cloned().or_else(|| {
                        pending_control(&state.view.annotations, &target, &state.view.trees, now)
                            .cloned()
                    });
                    if saved.is_some() {
                        context = serde_json::json!({"target": target_annotation});
                        return Ok(None);
                    }
                    let tree_id = match &target {
                        ControlTarget::Tree { tree } => tree,
                        ControlTarget::Task { tree, .. } => tree,
                    };
                    let tree = state.view.trees.iter().find(|row| row.id == *tree_id);
                    let task = match &target {
                        ControlTarget::Task { task, .. } => {
                            tree.and_then(|tree| tree.tasks.iter().find(|row| row.id == *task))
                        }
                        _ => None,
                    };
                    if tree.is_none()
                        || (matches!(target, ControlTarget::Task { .. })
                            && task.is_none_or(|task| task.status == TaskStatus::Retired))
                    {
                        return Err(TimelineError::new("Unknown available Timeline task"));
                    }
                    context = serde_json::json!({
                        "target": target_annotation,
                        "treeTitle": tree.map(|tree| tree.title.clone()),
                        "taskTitle": task.map(|task| task.title.clone()),
                    });
                    let annotation = Annotation {
                        id: id.clone(),
                        target: target_annotation,
                        text: text.clone(),
                        created_at: now,
                        reply: None,
                        control: Some(ControlState {
                            action: intent,
                            delivery: ControlDelivery::Sending,
                            outcome: None,
                        }),
                    };
                    annotation.validate()?;
                    dispatch = true;
                    saved = Some(annotation.clone());
                    Ok(Some(TimelineRecord::Annotation(AnnotationRecord {
                        version: 1,
                        session_id: state.session_id.clone(),
                        annotation,
                    })))
                })?;
                let saved = saved
                    .or_else(|| {
                        self.state
                            .view
                            .annotations
                            .iter()
                            .find(|annotation| annotation.id == id)
                            .cloned()
                    })
                    .ok_or_else(|| TimelineError::new("Timeline request was not saved"))?;
                let current = self
                    .state
                    .view
                    .annotations
                    .iter()
                    .find(|annotation| annotation.id == saved.id)
                    .cloned()
                    .unwrap_or(saved);
                Ok(UserEditResult::Control {
                    dispatch: dispatch
                        && current
                            .control
                            .as_ref()
                            .is_some_and(|control| control.outcome.is_none()),
                    annotation: current,
                    context,
                })
            }
            UserEdit::Delivery { id, delivery, .. } => {
                if delivery == ControlDelivery::Sending {
                    return Err(TimelineError::invalid_argument(
                        "delivery cannot be sending",
                    ));
                }
                self.append_if_changed(|state| {
                    let existing = state
                        .view
                        .annotations
                        .iter()
                        .find(|annotation| annotation.id == id)
                        .ok_or_else(|| TimelineError::new("Unknown Timeline request"))?;
                    if existing
                        .control
                        .as_ref()
                        .is_none_or(|control| control.delivery != ControlDelivery::Sending)
                    {
                        return Ok(None);
                    }
                    Ok(Some(TimelineRecord::Delivery(DeliveryRecord {
                        version: 1,
                        session_id: state.session_id.clone(),
                        id: id.clone(),
                        delivery,
                    })))
                })?;
                Ok(UserEditResult::Delivery)
            }
            UserEdit::Remove { tree, draft, .. } => {
                let mut removed = false;
                let mut is_draft = false;
                self.append_if_changed(|state| {
                    if draft == Some(true) && state.has_turn {
                        return Err(TimelineError::new("This conversation has started. Remove the task tree from its menu instead."));
                    }
                    if !state.view.trees.iter().any(|row| row.id == tree) { return Ok(None); }
                    removed = true;
                    is_draft = !state.has_turn;
                    Ok(Some(TimelineRecord::Remove(RemovalRecord { version: 1, session_id: state.session_id.clone(), tree_id: tree.clone() })))
                })?;
                Ok(UserEditResult::Remove {
                    removed,
                    notified: false,
                    draft: is_draft,
                })
            }
            UserEdit::Import {
                id,
                content,
                copy,
                continue_work,
                ..
            } => {
                let checkpoint = Checkpoint::from_string(&content)?;
                let canonical = serde_json::to_string(&checkpoint.to_json())
                    .map_err(|error| TimelineError::new(error.to_string()))?;
                let digest_input = if copy { id.clone() } else { sha256(&canonical) };
                let tree_id = new_id("tree", &sha256(&digest_input));
                let max_trees = self.config.max_trees;
                let max_tasks = self.config.max_tasks;
                let mut reused = false;
                self.append_if_changed(|state| {
                    if let Some(previous) = state.calls.iter().find(|call| call.id == id) {
                        if previous.tree != tree_id { return Err(TimelineError::new("Import request identity was already used for another checkpoint")); }
                        if !state.view.trees.iter().any(|tree| tree.id == tree_id) {
                            return Err(TimelineError::new("This import was removed. Start a new import to restore it."));
                        }
                        reused = true;
                        return Ok(None);
                    }
                    if state.prepared_import.as_ref().is_some_and(|prepared| prepared.call_id == id) {
                        if state.prepared_import.as_ref().is_some_and(|prepared| prepared.tree.id != tree_id) {
                            return Err(TimelineError::new("Import request identity was already used for another checkpoint"));
                        }
                        reused = true;
                        return Ok(None);
                    }
                    let existing = state.view.trees.iter().any(|tree| tree.id == tree_id);
                    if !existing && state.view.trees.len() >= max_trees {
                        return Err(TimelineError::new(format!("At most {} task trees; remove an unused tree first", max_trees)));
                    }
                    if checkpoint.tasks.len() > max_tasks {
                        return Err(TimelineError::new(format!("At most {} tasks per tree", max_tasks)));
                    }
                    let (restored, annotations, resume) = checkpoint.restore(&tree_id, now)?;
                    reused = existing;
                    let tree = if existing {
                        state.view.trees.iter().find(|tree| tree.id == tree_id).cloned().expect("existence checked")
                    } else { restored };
                    let notice_text = format!(
                        "Continue task tree {} ({}) from its saved progress. Tasks active at the checkpoint: {}. Preserve other user pauses and recheck blockers.",
                        serde_json::to_string(&tree.title).unwrap_or_else(|_| tree.title.clone()), tree.id,
                        if resume.is_empty() { "none".into() } else { resume.join(", ") },
                    );
                    Ok(Some(TimelineRecord::Import(ImportRecord {
                        version: 1, session_id: state.session_id.clone(), call_id: id.clone(), tree,
                        receipt: None, annotations: if existing { vec![] } else { annotations }, prepared: Some(true),
                        continuation: continue_work.then(|| ImportContinuation { id: Uuid::new_v4().to_string(), text: notice_text }),
                    })))
                })?;
                // Publication is deliberately a second record: a crash before import-ready leaves
                // the prepared payload private instead of exposing a partial import.
                self.append_if_changed(|state| {
                    if state
                        .prepared_import
                        .as_ref()
                        .is_none_or(|prepared| prepared.call_id != id)
                    {
                        return Ok(None);
                    }
                    Ok(Some(TimelineRecord::ImportReady(ImportReadyRecord {
                        version: 1,
                        session_id: state.session_id.clone(),
                        call_id: id.clone(),
                    })))
                })?;
                let call = self.state.calls.iter().find(|call| call.id == id);
                let notified = call
                    .is_some_and(|call| call.continuation.is_some() && call.notified == Some(true));
                Ok(UserEditResult::Import {
                    tree: tree_id,
                    reused,
                    notified,
                })
            }
        }
    }
}

fn current_millis() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

fn annotation_context(
    state: &TimelineState,
    target: &AnnotationTarget,
) -> Option<serde_json::Value> {
    match target {
        AnnotationTarget::Report { report } => {
            let report = state.view.reports.iter().find(|row| row.id == *report)?;
            Some(serde_json::json!({
                "kind": "report",
                "report": report.id,
                "start": crate::units::u053b::time::iso_timestamp(report.start),
                "end": crate::units::u053b::time::iso_timestamp(report.end),
                "level": report.level,
                "summary": report.summary,
            }))
        }
        AnnotationTarget::Tree { tree } | AnnotationTarget::Task { tree, .. } => {
            let tree_row = state.view.trees.iter().find(|row| row.id == *tree)?;
            let task = match target {
                AnnotationTarget::Task { task, .. } => {
                    tree_row.tasks.iter().find(|row| row.id == *task)
                }
                _ => None,
            };
            if matches!(target, AnnotationTarget::Task { .. })
                && task.is_none_or(|task| task.status == TaskStatus::Retired)
            {
                return None;
            }
            let progress = task.and_then(|task| {
                measure_all(&tree_row.tasks, false)
                    .get(&Some(task.id.clone()))
                    .map(|measure| {
                        serde_json::json!({
                            "progress": measure.progress,
                            "status": measure.status,
                        })
                    })
            });
            Some(serde_json::json!({
                "kind": if task.is_some() { "task" } else { "tree" },
                "tree": tree_row.id,
                "treeTitle": tree_row.title,
                "task": task.map(|task| task.id.clone()),
                "taskTitle": task.map(|task| task.title.clone()),
                "status": task.map(|task| task.status),
                "progress": progress,
                "description": task.map_or(tree_row.description.clone(), |task| task.description.clone()),
                "note": task.map_or(String::new(), |task| task.note.clone()),
                "priority": task.and_then(|task| task.priority),
                "details": task.map_or(String::new(), |task| task.details.clone()),
            }))
        }
    }
}

fn record_enters_or_leaves_p0(
    previous: &TimelineState,
    next: &TimelineState,
    record: &TimelineRecord,
) -> bool {
    let TimelineRecord::Priority(change) = record else {
        return false;
    };
    let before = previous
        .view
        .trees
        .iter()
        .find(|tree| tree.id == change.tree_id);
    let after = next
        .view
        .trees
        .iter()
        .find(|tree| tree.id == change.tree_id);
    let (Some(before), Some(after)) = (before, after) else {
        return false;
    };
    if change.priority == Some(Priority::P0)
        || before
            .tasks
            .iter()
            .find(|task| task.id == change.task_id)
            .is_some_and(|task| task.priority == Some(Priority::P0))
    {
        return true;
    }
    let before_priorities = priorities_of(&before.tasks);
    let after_priorities = priorities_of(&after.tasks);
    let before_priority = before_priorities.get(&change.task_id).copied().flatten();
    let after_priority = after_priorities.get(&change.task_id).copied().flatten();
    (before_priority == Some(Priority::P0)) != (after_priority == Some(Priority::P0))
}
