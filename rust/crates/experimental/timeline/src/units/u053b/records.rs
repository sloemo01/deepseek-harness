//! Durable Timeline record vocabulary.
//!
//! The TypeScript implementation validates these shapes with zod before they enter the
//! append-only Session log. Rust keeps the same camelCase wire names, closed object
//! semantics, bounds, and discriminator strings. Branded zod identifiers are strings here;
//! constructors and validators in this module enforce their invariants.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::{TimelineResult, require_id, require_text};

pub type TaskId = String;
pub type TreeId = String;
pub type ReportId = String;
pub type AnnotationId = String;
pub type TimeRange = (f64, f64);

pub const STATUSES: [&str; 6] = ["pending", "active", "paused", "blocked", "done", "retired"];
pub const PRIORITIES: [&str; 4] = ["P0", "P1", "P2", "P3"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "active")]
    Active,
    #[serde(rename = "paused")]
    Paused,
    #[serde(rename = "blocked")]
    Blocked,
    #[serde(rename = "done")]
    Done,
    #[serde(rename = "retired")]
    Retired,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Retired => "retired",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Priority {
    #[serde(rename = "P0")]
    P0,
    #[serde(rename = "P1")]
    P1,
    #[serde(rename = "P2")]
    P2,
    #[serde(rename = "P3")]
    P3,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::P0 => "P0",
            Self::P1 => "P1",
            Self::P2 => "P2",
            Self::P3 => "P3",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskMode {
    #[serde(rename = "serial")]
    Serial,
    #[serde(rename = "parallel")]
    Parallel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ControlTarget {
    #[serde(rename = "tree")]
    Tree { tree: TreeId },
    #[serde(rename = "task")]
    Task { tree: TreeId, task: TaskId },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum AnnotationTarget {
    #[serde(rename = "tree")]
    Tree { tree: TreeId },
    #[serde(rename = "task")]
    Task { tree: TreeId, task: TaskId },
    #[serde(rename = "report")]
    Report { report: ReportId },
}

impl AnnotationTarget {
    pub fn control(&self) -> Option<ControlTarget> {
        match self {
            Self::Tree { tree } => Some(ControlTarget::Tree { tree: tree.clone() }),
            Self::Task { tree, task } => Some(ControlTarget::Task {
                tree: tree.clone(),
                task: task.clone(),
            }),
            Self::Report { .. } => None,
        }
    }
}

impl From<ControlTarget> for AnnotationTarget {
    fn from(value: ControlTarget) -> Self {
        match value {
            ControlTarget::Tree { tree } => Self::Tree { tree },
            ControlTarget::Task { tree, task } => Self::Task { tree, task },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlAction {
    #[serde(rename = "pause")]
    Pause,
    #[serde(rename = "resume")]
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlDelivery {
    #[serde(rename = "sending")]
    Sending,
    #[serde(rename = "accepted")]
    Accepted,
    #[serde(rename = "unknown")]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlOutcomeStatus {
    #[serde(rename = "applied")]
    Applied,
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "unavailable")]
    Unavailable,
    #[serde(rename = "answered")]
    Answered,
    #[serde(rename = "superseded")]
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlOutcome {
    pub status: ControlOutcomeStatus,
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlState {
    pub action: ControlAction,
    pub delivery: ControlDelivery,
    pub outcome: Option<ControlOutcome>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnotationReply {
    pub text: String,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    pub id: AnnotationId,
    pub target: AnnotationTarget,
    pub text: String,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
    pub reply: Option<AnnotationReply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<ControlState>,
}

impl Annotation {
    pub fn validate(&self) -> TimelineResult<()> {
        validate_annotation_id(&self.id)?;
        require_text(&self.text, "annotation text", 4000, 1)?;
        validate_timestamp(self.created_at, "createdAt")?;
        if matches!(self.target, AnnotationTarget::Report { .. }) && self.control.is_some() {
            return Err(super::error::invalid(
                "annotation",
                "Control requests address a task or tree",
            ));
        }
        if let Some(reply) = &self.reply {
            require_text(&reply.text, "reply text", 4000, 1)?;
            validate_timestamp(reply.created_at, "reply createdAt")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRevision {
    pub parent: Option<TaskId>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    #[serde(rename = "progress")]
    pub progress: f64,
    #[serde(rename = "previousProgress")]
    pub previous_progress: Option<f64>,
    pub done: [f64; 2],
    pub weight: f64,
    pub note: String,
    pub details: String,
    pub priority: Option<Priority>,
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: TaskId,
    pub parent: Option<TaskId>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub status: TaskStatus,
    pub done: [f64; 2],
    #[serde(rename = "timeShare")]
    pub time_share: f64,
    pub remaining: Option<f64>,
    pub mode: TaskMode,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub details: String,
    #[serde(default)]
    pub priority: Option<Priority>,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
    #[serde(rename = "updatedAt")]
    pub updated_at: f64,
    #[serde(default)]
    pub history: Vec<TaskRevision>,
}

impl Task {
    pub fn validate(&self) -> TimelineResult<()> {
        require_id(&self.id, "task id")?;
        require_text(&self.title, "task title", 120, 1)?;
        if self.description.len() > 320 || self.note.len() > 400 || self.details.len() > 4000 {
            return Err(super::error::invalid(
                "task",
                "description, note, or details exceeds its bound",
            ));
        }
        if self.done[1] <= 0.0 || self.done[0] < 0.0 || self.done[0] > self.done[1] {
            return Err(super::error::invalid(
                "done",
                "expected [completed,total] with 0 <= completed <= total and total > 0",
            ));
        }
        if self.time_share <= 0.0 || !self.time_share.is_finite() {
            return Err(super::error::invalid(
                "timeShare",
                "expected a positive finite number",
            ));
        }
        if self
            .remaining
            .is_some_and(|value| value < 0.0 || !value.is_finite())
        {
            return Err(super::error::invalid(
                "remaining",
                "expected a nonnegative finite number or null",
            ));
        }
        Ok(())
    }
}

/// Model-authored patch. `weight` in the public tool schema is translated to `time_share`
/// before this structure is built.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPatch {
    pub id: TaskId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Option<TaskId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TaskStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<[f64; 2]>,
    #[serde(rename = "timeShare", default, skip_serializing_if = "Option::is_none")]
    pub time_share: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<TaskMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtree: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tree {
    pub id: TreeId,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tasks: Vec<Task>,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
    #[serde(
        rename = "lastTaskUpdate",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub last_task_update: Option<f64>,
}

impl Tree {
    pub fn validate(&self) -> TimelineResult<()> {
        require_id(&self.id, "tree id")?;
        require_text(&self.title, "tree title", 120, 1)?;
        if self.description.len() > 320 {
            return Err(super::error::invalid(
                "description",
                "at most 320 characters",
            ));
        }
        for task in &self.tasks {
            task.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskReceiptItem {
    pub id: TaskId,
    pub title: String,
    pub note: String,
    pub status: TaskStatus,
    pub before: f64,
    pub after: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskReceipt {
    pub version: u8,
    pub tree: TreeId,
    pub title: String,
    pub branch: Option<String>,
    pub at: f64,
    #[serde(rename = "previousAt")]
    pub previous_at: Option<f64>,
    pub before: f64,
    pub after: f64,
    pub total: u32,
    pub tasks: Vec<TaskReceiptItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub progress: Vec<String>,
    #[serde(default)]
    pub uncertainties: Vec<String>,
    #[serde(rename = "userActions", default)]
    pub user_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activity {
    pub start: f64,
    #[serde(rename = "olderWorkMs")]
    pub older_work_ms: f64,
    pub ranges: Vec<TimeRange>,
    pub open: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportSource {
    #[serde(rename = "model")]
    Model,
    #[serde(rename = "no-activity")]
    NoActivity,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntervalReport {
    pub id: ReportId,
    pub level: u32,
    pub start: f64,
    pub end: f64,
    #[serde(rename = "createdAt", default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<f64>,
    pub policy: String,
    pub children: Vec<ReportId>,
    pub source: ReportSource,
    #[serde(rename = "toolCount")]
    pub tool_count: u64,
    pub covered: u64,
    #[serde(rename = "contextSeq")]
    pub context_seq: u64,
    #[serde(rename = "workMs", default, skip_serializing_if = "Option::is_none")]
    pub work_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranges: Option<Vec<TimeRange>>,
    pub summary: Summary,
}

impl IntervalReport {
    pub fn validate(&self) -> TimelineResult<()> {
        require_id(&self.id, "report id")?;
        validate_timestamp(self.start, "report start")?;
        validate_timestamp(self.end, "report end")?;
        if self.end <= self.start {
            return Err(super::error::invalid("report", "end must follow start"));
        }
        if self.level > 4 {
            return Err(super::error::invalid("level", "at most 4"));
        }
        if let Some(ranges) = &self.ranges {
            for &(start, end) in ranges {
                if end <= start || start < self.start || end > self.end {
                    return Err(super::error::invalid(
                        "ranges",
                        "work ranges must stay inside report coverage",
                    ));
                }
            }
        }
        if self.summary.progress.is_empty() || self.summary.progress.len() > 4 {
            return Err(super::error::invalid(
                "summary.progress",
                "expected 1–4 entries",
            ));
        }
        for value in self
            .summary
            .progress
            .iter()
            .chain(&self.summary.uncertainties)
            .chain(&self.summary.user_actions)
        {
            require_text(value, "summary entry", 600, 1)?;
        }
        if self.summary.uncertainties.len() > 5 || self.summary.user_actions.len() > 5 {
            return Err(super::error::invalid(
                "summary",
                "uncertainties and userActions hold at most 5 entries",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineView {
    pub trees: Vec<Tree>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(rename = "activeTreeId")]
    pub active_tree_id: Option<TreeId>,
    pub reports: Vec<IntervalReport>,
    pub error: Option<String>,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            trees: vec![],
            annotations: vec![],
            active_tree_id: None,
            reports: vec![],
            error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
    pub tree: Tree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<TaskReceipt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportContinuation {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
    pub tree: Tree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<TaskReceipt>,
    pub annotations: Vec<Annotation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ImportContinuation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportReadyRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovalRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "treeId")]
    pub tree_id: TreeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
    #[serde(rename = "treeId")]
    pub tree_id: TreeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnotationRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub annotation: Annotation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: AnnotationId,
    pub text: String,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: AnnotationId,
    pub delivery: ControlDelivery,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriorityRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "treeId")]
    pub tree_id: TreeId,
    #[serde(rename = "taskId")]
    pub task_id: TaskId,
    pub priority: Option<Priority>,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub report: IntervalReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailureRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: ReportId,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: ReportId,
    #[serde(rename = "contextSeq")]
    pub context_seq: u64,
    #[serde(rename = "prefixLength")]
    pub prefix_length: u64,
    pub request: Value,
}

/// Discriminated Timeline record carried in a Session event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum TimelineRecord {
    #[serde(rename = "plugin:timeline/import")]
    Import(ImportRecord),
    #[serde(rename = "plugin:timeline/import-ready")]
    ImportReady(ImportReadyRecord),
    #[serde(rename = "plugin:timeline/remove")]
    Remove(RemovalRecord),
    #[serde(rename = "plugin:timeline/tree")]
    Tree(TreeRecord),
    #[serde(rename = "plugin:timeline/select")]
    Select(SelectionRecord),
    #[serde(rename = "plugin:timeline/report")]
    Report(ReportRecord),
    #[serde(rename = "plugin:timeline/annotation")]
    Annotation(AnnotationRecord),
    #[serde(rename = "plugin:timeline/reply")]
    Reply(ReplyRecord),
    #[serde(rename = "plugin:timeline/delivery")]
    Delivery(DeliveryRecord),
    #[serde(rename = "plugin:timeline/priority")]
    Priority(PriorityRecord),
    #[serde(rename = "plugin:timeline/request")]
    Request(RequestRecord),
    #[serde(rename = "plugin:timeline/failure")]
    Failure(FailureRecord),
}

impl TimelineRecord {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Import(row) => &row.session_id,
            Self::ImportReady(row) => &row.session_id,
            Self::Remove(row) => &row.session_id,
            Self::Tree(row) => &row.session_id,
            Self::Select(row) => &row.session_id,
            Self::Report(row) => &row.session_id,
            Self::Annotation(row) => &row.session_id,
            Self::Reply(row) => &row.session_id,
            Self::Delivery(row) => &row.session_id,
            Self::Priority(row) => &row.session_id,
            Self::Request(row) => &row.session_id,
            Self::Failure(row) => &row.session_id,
        }
    }

    pub fn to_data_json(&self) -> Result<Value, serde_json::Error> {
        match self {
            Self::Import(row) => serde_json::to_value(row),
            Self::ImportReady(row) => serde_json::to_value(row),
            Self::Remove(row) => serde_json::to_value(row),
            Self::Tree(row) => serde_json::to_value(row),
            Self::Select(row) => serde_json::to_value(row),
            Self::Report(row) => serde_json::to_value(row),
            Self::Annotation(row) => serde_json::to_value(row),
            Self::Reply(row) => serde_json::to_value(row),
            Self::Delivery(row) => serde_json::to_value(row),
            Self::Priority(row) => serde_json::to_value(row),
            Self::Request(row) => serde_json::to_value(row),
            Self::Failure(row) => serde_json::to_value(row),
        }
    }
}

impl TimelineRecord {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Import(_) => "plugin:timeline/import",
            Self::ImportReady(_) => "plugin:timeline/import-ready",
            Self::Remove(_) => "plugin:timeline/remove",
            Self::Tree(_) => "plugin:timeline/tree",
            Self::Select(_) => "plugin:timeline/select",
            Self::Report(_) => "plugin:timeline/report",
            Self::Annotation(_) => "plugin:timeline/annotation",
            Self::Reply(_) => "plugin:timeline/reply",
            Self::Delivery(_) => "plugin:timeline/delivery",
            Self::Priority(_) => "plugin:timeline/priority",
            Self::Request(_) => "plugin:timeline/request",
            Self::Failure(_) => "plugin:timeline/failure",
        }
    }
}

pub fn validate_timestamp(value: f64, field: &str) -> TimelineResult<()> {
    if !value.is_finite() || value < 0.0 || value > 8_640_000_000_000_000.0 {
        return Err(super::error::invalid(
            field,
            "expected a nonnegative millisecond timestamp",
        ));
    }
    Ok(())
}

pub fn validate_annotation_id(value: &str) -> TimelineResult<()> {
    let uuidish = value.len() == 36
        && value.chars().enumerate().all(|(index, ch)| match index {
            8 | 13 | 18 | 23 => ch == '-',
            _ => ch.is_ascii_hexdigit(),
        });
    let legacy = value.len() == 21
        && value.starts_with("note-")
        && value[5..]
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase());
    if uuidish || legacy {
        Ok(())
    } else {
        Err(super::error::invalid(
            "annotation id",
            "expected a UUID or note-<16 lowercase hex>",
        ))
    }
}

/** Match Harness Job-style IDs; a supplied digest keeps new-tree retries repeatable. */
pub fn new_id(kind: &str, hex: &str) -> String {
    let normalized: String = hex.chars().filter(|ch| *ch != '-').collect();
    let suffix: String = normalized.chars().take(16).collect();
    format!("{kind}-{suffix}")
}

/// Parse and validate a typed record envelope. This is the Rust counterpart of the
/// zod schema map: malformed JSON and wrong session ownership are refused before folding.
pub fn parse_record(type_name: &str, data: Value) -> Result<TimelineRecord, serde_json::Error> {
    match type_name {
        "plugin:timeline/import" => serde_json::from_value(data).map(TimelineRecord::Import),
        "plugin:timeline/import-ready" => {
            serde_json::from_value(data).map(TimelineRecord::ImportReady)
        }
        "plugin:timeline/remove" => serde_json::from_value(data).map(TimelineRecord::Remove),
        "plugin:timeline/tree" => serde_json::from_value(data).map(TimelineRecord::Tree),
        "plugin:timeline/select" => serde_json::from_value(data).map(TimelineRecord::Select),
        "plugin:timeline/report" => serde_json::from_value(data).map(TimelineRecord::Report),
        "plugin:timeline/annotation" => {
            serde_json::from_value(data).map(TimelineRecord::Annotation)
        }
        "plugin:timeline/reply" => serde_json::from_value(data).map(TimelineRecord::Reply),
        "plugin:timeline/delivery" => serde_json::from_value(data).map(TimelineRecord::Delivery),
        "plugin:timeline/priority" => serde_json::from_value(data).map(TimelineRecord::Priority),
        "plugin:timeline/request" => serde_json::from_value(data).map(TimelineRecord::Request),
        "plugin:timeline/failure" => serde_json::from_value(data).map(TimelineRecord::Failure),
        _ => serde_json::from_value(Value::Null).map(|_: Value| unreachable!()),
    }
}
