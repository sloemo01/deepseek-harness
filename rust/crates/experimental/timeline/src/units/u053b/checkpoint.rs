//! Portable version-one task-tree checkpoints.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::error::{TimelineError, TimelineResult, invalid};
use super::records::{
    Annotation, AnnotationTarget, Priority, Task, TaskPatch, TaskRevision, TaskStatus, Tree, new_id,
};
use super::tasks::{patch_tasks, record_task_history};

/// Maximum encoded size of an imported task tree.
pub const CHECKPOINT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointTask {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub title: String,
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
        let data: CheckpointData =
            serde_json::from_value(input).map_err(|error| invalid("Timeline checkpoint", error))?;
        if data.format != "dsh-timeline-tree" || data.version != 1 {
            return Err(invalid(
                "Timeline checkpoint",
                "expected format dsh-timeline-tree version 1",
            ));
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
            patch_tasks(&saved, &patches, now, 1000, "checkpoint")?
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
