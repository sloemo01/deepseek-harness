//! Portable version-one task-tree checkpoints.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::error::{TimelineError, TimelineResult, invalid, require_id, require_text};
use super::records::{
    Annotation, AnnotationTarget, Priority, Task, TaskPatch, TaskRevision, TaskStatus, Tree,
    new_id, validate_timestamp,
};
use super::tasks::{patch_tasks, record_task_history};

/// Maximum encoded size of an imported task tree.
pub const CHECKPOINT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointTask {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TaskStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Option<Priority>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Vec<TaskRevision>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointReply {
    pub text: String,
    #[serde(rename = "createdAt", default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointDiscussion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub text: String,
    #[serde(rename = "createdAt", default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<CheckpointReply>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointData {
    pub format: String,
    pub version: u8,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "elapsedMs", default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<f64>,
    pub tasks: Vec<CheckpointTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussions: Option<Vec<CheckpointDiscussion>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Map<String, Value>>,
}

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn valid_optional_timestamp(value: Option<f64>, field: &str) -> TimelineResult<()> {
    if let Some(value) = value {
        validate_timestamp(value, field)?;
    }
    Ok(())
}

fn validate_file_task(task: &mut CheckpointTask) -> TimelineResult<()> {
    task.id = task.id.trim().to_owned();
    if let Some(parent) = &mut task.parent {
        *parent = parent.trim().to_owned();
    }
    require_id(&task.id, "task id")?;
    if let Some(parent) = &task.parent {
        require_id(parent, "parent task id")?;
    }
    task.title = task.title.trim().to_owned();
    require_text(&task.title, "task title", 120, 1)?;
    if task
        .description
        .as_ref()
        .is_some_and(|text| text.encode_utf16().count() > 320)
        || task
            .note
            .as_ref()
            .is_some_and(|text| text.encode_utf16().count() > 400)
        || task
            .details
            .as_ref()
            .is_some_and(|text| text.encode_utf16().count() > 4000)
    {
        return Err(invalid(
            "task",
            "description, note, or details exceeds its bound",
        ));
    }
    if let Some(done) = task.done {
        if !done[0].is_finite() || !done[1].is_finite() || done[0] < 0.0 || done[1] <= 0.0 {
            return Err(invalid(
                "done",
                "completed units must be nonnegative and total units positive",
            ));
        }
    }
    if task
        .weight
        .is_some_and(|weight| weight <= 0.0 || !weight.is_finite())
    {
        return Err(invalid("weight", "expected a positive finite number"));
    }
    if let Some(history) = &mut task.history {
        for revision in history {
            revision.normalize();
            revision.validate()?;
        }
    }
    Ok(())
}

fn validate_discussion(note: &mut CheckpointDiscussion) -> TimelineResult<()> {
    if let Some(task) = &mut note.task {
        *task = task.trim().to_owned();
    }
    if let Some(task) = &note.task {
        require_id(task, "task id")?;
    }
    note.text = note.text.trim().to_owned();
    require_text(&note.text, "annotation text", 4000, 1)?;
    valid_optional_timestamp(note.created_at, "createdAt")?;
    if let Some(reply) = &mut note.reply {
        reply.text = reply.text.trim().to_owned();
        require_text(&reply.text, "reply text", 4000, 1)?;
        valid_optional_timestamp(reply.created_at, "reply createdAt")?;
    }
    Ok(())
}

fn canonical_json_numbers(value: Value) -> Value {
    match value {
        Value::Array(rows) => Value::Array(rows.into_iter().map(canonical_json_numbers).collect()),
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(key, value)| (key, canonical_json_numbers(value)))
                .collect(),
        ),
        Value::Number(number) => match number.as_f64() {
            Some(value)
                if value.is_finite()
                    && value.fract() == 0.0
                    && value >= 0.0
                    && value <= u64::MAX as f64 =>
            {
                Value::Number(serde_json::Number::from(value as u64))
            }
            Some(value)
                if value.is_finite()
                    && value.fract() == 0.0
                    && value < 0.0
                    && value >= i64::MIN as f64 =>
            {
                Value::Number(serde_json::Number::from(value as i64))
            }
            _ => Value::Number(number),
        },
        other => other,
    }
}

/// Portable version-one plan data, independent of Session storage and plugin versions.
#[derive(Debug, Clone, PartialEq)]
pub struct Checkpoint {
    pub data: CheckpointData,
    pub tasks: Vec<Task>,
}

impl Checkpoint {
    /// Validate a UTF-8-sized JSON file and its complete task graph before any write.
    pub fn from_string(text: &str) -> TimelineResult<Self> {
        if text.len() > CHECKPOINT_BYTES {
            return Err(TimelineError::new("Timeline checkpoint exceeds 2 MiB"));
        }
        let value: Value =
            serde_json::from_str(text).map_err(|error| invalid("Timeline checkpoint", error))?;
        Self::from_json(value)
    }

    /// Normalize file values through the same graph and progress checks as task edits.
    pub fn from_json(input: Value) -> TimelineResult<Self> {
        let mut data: CheckpointData =
            serde_json::from_value(input).map_err(|error| invalid("Timeline checkpoint", error))?;
        if data.format != "dsh-timeline-tree" || data.version != 1 {
            return Err(invalid(
                "Timeline checkpoint",
                "expected format dsh-timeline-tree version 1",
            ));
        }
        data.title = data.title.trim().to_owned();
        require_text(&data.title, "title", 120, 1)?;
        if data
            .description
            .as_ref()
            .is_some_and(|text| text.encode_utf16().count() > 320)
        {
            return Err(invalid("description", "at most 320 characters"));
        }
        if data.elapsed_ms.is_some_and(|elapsed| {
            elapsed < 0.0 || elapsed > MAX_SAFE_INTEGER || !elapsed.is_finite()
        }) {
            return Err(invalid("elapsedMs", "expected a nonnegative safe integer"));
        }
        if data.tasks.len() > 1000 {
            return Err(invalid("Timeline checkpoint", "at most 1000 tasks"));
        }
        if data
            .discussions
            .as_ref()
            .is_some_and(|rows| rows.len() > 10000)
        {
            return Err(invalid("Timeline checkpoint", "at most 10000 discussions"));
        }
        for task in &mut data.tasks {
            validate_file_task(task)?;
        }
        if let Some(discussions) = &mut data.discussions {
            for note in discussions {
                validate_discussion(note)?;
            }
        }
        let mut patches = Vec::new();
        let mut priorities = std::collections::HashMap::new();
        let mut histories = std::collections::HashMap::new();
        for task in &data.tasks {
            priorities.insert(task.id.clone(), task.priority.clone().flatten());
            histories.insert(task.id.clone(), task.history.clone().unwrap_or_default());
            patches.push(TaskPatch {
                id: task.id.clone(),
                parent: task.parent.clone().map(Some),
                title: Some(task.title.clone()),
                description: task.description.clone(),
                status: task.status,
                done: task.done,
                time_share: task.weight,
                note: task.note.clone(),
                details: task.details.clone(),
                ..Default::default()
            });
        }
        let mut tasks = if patches.is_empty() {
            vec![]
        } else {
            patch_tasks(&[], &patches, 0.0, 1000, "checkpoint")?
        };
        for task in &mut tasks {
            task.priority = priorities.get(&task.id).copied().flatten();
            task.history = histories.get(&task.id).cloned().unwrap_or_default();
        }
        let ids: std::collections::HashSet<&str> =
            tasks.iter().map(|task| task.id.as_str()).collect();
        if data.discussions.as_ref().is_some_and(|rows| {
            rows.iter().any(|note| {
                note.task
                    .as_ref()
                    .is_some_and(|task| !ids.contains(task.as_str()))
            })
        }) {
            return Err(TimelineError::new(
                "Timeline checkpoint discussion refers to an unknown task",
            ));
        }
        Ok(Self { data, tasks })
    }

    /// Export one acknowledged tree and its ordinary user discussions without live requests.
    pub fn from_tree(
        tree: &Tree,
        annotations: &[Annotation],
        now: f64,
        session_id: &str,
        plugin_version: Option<&str>,
    ) -> Self {
        let done = tree
            .tasks
            .iter()
            .all(|task| matches!(task.status, TaskStatus::Done | TaskStatus::Retired));
        let end = if done {
            tree.tasks
                .iter()
                .map(|task| task.updated_at)
                .fold(tree.created_at, f64::max)
        } else {
            now
        };
        let mut metadata = Map::new();
        metadata.insert(
            "plugin".into(),
            Value::String("@deepseek-ai/dsh-timeline".into()),
        );
        if let Some(version) = plugin_version {
            metadata.insert("pluginVersion".into(), Value::String(version.into()));
        }
        metadata.insert(
            "exportedAt".into(),
            Value::String(super::time::iso_timestamp(now)),
        );
        metadata.insert("sourceSessionId".into(), Value::String(session_id.into()));
        metadata.insert("sourceTreeId".into(), Value::String(tree.id.clone()));
        metadata.insert(
            "treeCreatedAt".into(),
            Value::String(super::time::iso_timestamp(tree.created_at)),
        );
        metadata.insert(
            "lastTaskUpdatedAt".into(),
            Value::String(super::time::iso_timestamp(
                tree.tasks
                    .iter()
                    .map(|task| task.updated_at)
                    .fold(tree.created_at, f64::max),
            )),
        );
        let discussions = annotations
            .iter()
            .filter(|note| {
                note.control.is_none()
                    && match &note.target {
                        AnnotationTarget::Tree { tree: id } => id == &tree.id,
                        AnnotationTarget::Task { tree: id, .. } => id == &tree.id,
                        AnnotationTarget::Report { .. } => false,
                    }
            })
            .map(|note| CheckpointDiscussion {
                task: match &note.target {
                    AnnotationTarget::Task { task, .. } => Some(task.clone()),
                    _ => None,
                },
                text: note.text.clone(),
                created_at: Some(note.created_at),
                reply: note.reply.as_ref().map(|reply| CheckpointReply {
                    text: reply.text.clone(),
                    created_at: Some(reply.created_at),
                }),
            })
            .collect::<Vec<_>>();
        let data = CheckpointData {
            format: "dsh-timeline-tree".into(),
            version: 1,
            title: tree.title.clone(),
            description: (!tree.description.is_empty()).then(|| tree.description.clone()),
            elapsed_ms: Some((end - tree.created_at).max(0.0)),
            tasks: vec![],
            discussions: Some(discussions),
            metadata: Some(metadata),
        };
        Self {
            data,
            tasks: tree.tasks.clone(),
        }
    }

    /// Return canonical readable fields; empty text, defaults, and inert metadata are omitted.
    pub fn to_json(&self) -> CheckpointData {
        let parents: std::collections::HashSet<&str> = self
            .tasks
            .iter()
            .filter(|task| task.status != TaskStatus::Retired)
            .filter_map(|task| task.parent.as_deref())
            .collect();
        CheckpointData {
            format: "dsh-timeline-tree".into(),
            version: 1,
            title: self.data.title.clone(),
            description: self
                .data
                .description
                .clone()
                .filter(|text| !text.is_empty()),
            elapsed_ms: self.data.elapsed_ms.filter(|elapsed| *elapsed != 0.0),
            tasks: self
                .tasks
                .iter()
                .map(|task| CheckpointTask {
                    id: task.id.clone(),
                    title: task.title.clone(),
                    parent: task.parent.clone(),
                    description: (!task.description.is_empty()).then(|| task.description.clone()),
                    status: (!parents.contains(task.id.as_str())
                        && task.status != TaskStatus::Pending)
                        .then_some(task.status),
                    done: (!parents.contains(task.id.as_str()) && task.done != [0.0, 1.0])
                        .then_some(task.done),
                    weight: (task.time_share != 1.0).then_some(task.time_share),
                    note: (!task.note.is_empty()).then(|| task.note.clone()),
                    details: (!task.details.is_empty()).then(|| task.details.clone()),
                    priority: task.priority.map(|priority| Some(priority)),
                    history: (!task.history.is_empty()).then(|| task.history.clone()),
                })
                .collect(),
            discussions: self
                .data
                .discussions
                .clone()
                .filter(|rows| !rows.is_empty()),
            metadata: None,
        }
    }

    /// Encode a checkpoint that the same bounded reader can import.
    pub fn to_string(&self) -> TimelineResult<String> {
        let mut value = serde_json::to_value(self.to_json())
            .map_err(|error| TimelineError::new(error.to_string()))?;
        if let (Some(metadata), Some(object)) = (&self.data.metadata, value.as_object_mut()) {
            object.insert("metadata".into(), Value::Object(metadata.clone()));
        }
        let value = canonical_json_numbers(value);
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&value)
                .map_err(|error| TimelineError::new(error.to_string()))?
        );
        if text.len() > CHECKPOINT_BYTES {
            return Err(TimelineError::new("Timeline checkpoint exceeds 2 MiB"));
        }
        Ok(text)
    }

    /// Create detached local identities; imported active leaves wait for explicit continuation.
    pub fn restore(
        &self,
        id: &str,
        now: f64,
    ) -> TimelineResult<(Tree, Vec<Annotation>, Vec<String>)> {
        let id = id.trim();
        require_id(id, "tree id")?;
        let saved = self.tasks.clone();
        let parents: std::collections::HashSet<&str> = self
            .tasks
            .iter()
            .filter(|task| task.status != TaskStatus::Retired)
            .filter_map(|task| task.parent.as_deref())
            .collect();
        let active: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|task| !parents.contains(task.id.as_str()) && task.status == TaskStatus::Active)
            .collect();
        let paused = if active.is_empty() {
            saved.clone()
        } else {
            let patches: Vec<TaskPatch> = active
                .iter()
                .map(|task| TaskPatch {
                    id: task.id.clone(),
                    status: Some(TaskStatus::Paused),
                    note: Some(if task.note.is_empty() {
                        "Imported checkpoint; awaiting continuation.".into()
                    } else {
                        task.note.clone()
                    }),
                    ..Default::default()
                })
                .collect();
            patch_tasks(&saved, &patches, now, 1000, "edit")?
        };
        let tasks = record_task_history(&saved, &paused, now)
            .into_iter()
            .map(|mut task| {
                task.created_at = now;
                task.updated_at = now;
                task
            })
            .collect::<Vec<_>>();
        let annotations = self
            .data
            .discussions
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|note| Annotation {
                id: new_id("note", &Uuid::new_v4().simple().to_string()),
                target: match note.task {
                    Some(task) => AnnotationTarget::Task {
                        tree: id.into(),
                        task,
                    },
                    None => AnnotationTarget::Tree { tree: id.into() },
                },
                text: note.text,
                created_at: note.created_at.unwrap_or(now),
                reply: note.reply.map(|reply| super::records::AnnotationReply {
                    text: reply.text,
                    created_at: reply.created_at.unwrap_or(now),
                }),
                control: None,
            })
            .collect::<Vec<_>>();
        Ok((
            Tree {
                id: id.into(),
                title: self.data.title.clone(),
                description: self.data.description.clone().unwrap_or_default(),
                tasks,
                created_at: (now - self.data.elapsed_ms.unwrap_or(0.0)).max(0.0),
                last_task_update: None,
            },
            annotations,
            active.iter().map(|task| task.id.clone()).collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u057a::tasks::{measure_all, priorities_of};

    const FIXTURE: &str = include_str!("checkpoint.fixture.json");

    #[test]
    fn fixture_restores_hierarchy_priorities_progress_and_discussions() {
        let file = Checkpoint::from_string(FIXTURE).expect("fixture checkpoint");
        let (tree, annotations, resume) = file.restore("copied", 300000.0).expect("restore");
        assert_eq!(resume, vec!["verify"]);
        assert_eq!(tree.created_at, 180000.0);
        let restored_measure = measure_all(&tree.tasks, false);
        let file_measure = measure_all(&file.tasks, false);
        assert_eq!(
            restored_measure.get(&None).unwrap().progress,
            file_measure.get(&None).unwrap().progress,
        );
        let verify = tree.tasks.iter().find(|task| task.id == "verify").unwrap();
        assert_eq!(verify.status, TaskStatus::Paused);
        assert_eq!(verify.done, [2.0, 5.0]);
        assert_eq!(verify.time_share, 1.75);
        assert_eq!(verify.priority, Some(Priority::P0));
        assert_eq!(priorities_of(&tree.tasks)["read"], Some(Priority::P1));
        assert_eq!(annotations.len(), 1);
        assert_eq!(
            annotations[0].target,
            AnnotationTarget::Task {
                tree: "copied".into(),
                task: "verify".into(),
            }
        );
        assert_eq!(
            annotations[0].reply.as_ref().unwrap().text,
            "The restart check is still open."
        );
    }

    #[test]
    fn export_roundtrip_omits_inert_metadata_but_serializes_descriptive_metadata() {
        let file = Checkpoint::from_string(FIXTURE).expect("fixture checkpoint");
        let json = file.to_json();
        assert!(json.metadata.is_none());
        let encoded = file.to_string().expect("bounded export");
        let parsed: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            parsed["metadata"]["plugin"],
            Value::String("@magolor/dsh-timeline".into())
        );
        let reread = Checkpoint::from_string(&encoded).expect("roundtrip");
        assert_eq!(reread.to_json(), json);
    }

    #[test]
    fn empty_plan_preserves_tree_discussions_and_default_clocks() {
        let file = Checkpoint::from_json(serde_json::json!({
            "format": "dsh-timeline-tree",
            "version": 1,
            "title": "New plan",
            "tasks": [],
            "discussions": [
                {"text": "Review the plan."},
                {"text": "Next step?", "reply": {"text": "Start with setup."}}
            ]
        }))
        .expect("empty checkpoint");
        let (tree, annotations, resume) = file.restore("new-tree", 1000.0).expect("restore");
        assert!(tree.tasks.is_empty());
        assert!(resume.is_empty());
        assert_eq!(tree.created_at, 1000.0);
        assert_eq!(annotations.len(), 2);
        assert!(annotations.iter().all(|note| note.created_at == 1000.0));
        assert_eq!(annotations[1].reply.as_ref().unwrap().created_at, 1000.0);
        let encoded: Value = serde_json::from_str(&file.to_string().unwrap()).unwrap();
        assert!(encoded.get("metadata").is_none());
    }

    #[test]
    fn rejects_damaged_checkpoint_before_restore() {
        for value in [
            serde_json::json!(null),
            serde_json::json!({"format":"dsh-timeline-tree","version":2,"title":"x","tasks":[]}),
            serde_json::json!({"format":"dsh-timeline-tree","version":1,"title":"x","tasks":[{"id":"self","title":"Cycle","parent":"self"}]}),
            serde_json::json!({"format":"dsh-timeline-tree","version":1,"title":"x","tasks":[{"id":"missing","title":"Missing","parent":"absent"}]}),
            serde_json::json!({"format":"dsh-timeline-tree","version":1,"title":"x","tasks":[{"id":"bad","title":"Bad","done":[6,5]}]}),
            serde_json::json!({"format":"dsh-timeline-tree","version":1,"title":"x","tasks":[],"discussions":[{"task":"absent","text":"Unknown"}]}),
            serde_json::json!({"format":"dsh-timeline-tree","version":1,"title":"x","tasks":[],"discussions":[{"text":"Invalid","createdAt":9007199254740991.0}]}),
            serde_json::json!({"format":"dsh-timeline-tree","version":1,"title":"x","tasks":[],"requiredNewBehavior":true}),
        ] {
            assert!(Checkpoint::from_json(value).is_err());
        }
    }

    #[test]
    fn trims_schema_text_before_validation() {
        let file = Checkpoint::from_json(serde_json::json!({
            "format": "dsh-timeline-tree",
            "version": 1,
            "title": "  Trimmed plan  ",
            "tasks": [{"id":"one","title":"  Trimmed task  "}],
            "discussions": [{"text":"  Trimmed note  "}]
        }))
        .expect("trimmed checkpoint");
        assert_eq!(file.data.title, "Trimmed plan");
        assert_eq!(file.tasks[0].title, "Trimmed task");
        assert_eq!(file.data.discussions.unwrap()[0].text, "Trimmed note");
    }
}
