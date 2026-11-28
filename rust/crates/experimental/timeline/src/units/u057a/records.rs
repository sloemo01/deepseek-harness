//! Durable Timeline record vocabulary.
//!
//! The TypeScript implementation validates these shapes with zod before they enter the
//! append-only Session log. Rust keeps the same camelCase wire names, closed object
//! semantics, bounds, and discriminator strings. Branded zod identifiers are strings here;
//! constructors and validators in this module enforce their invariants.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::{TimelineResult, require_id, require_text, utf16_len};

pub type TaskId = String;
pub type TreeId = String;
pub type ReportId = String;
pub type AnnotationId = String;
pub type TimeRange = (f64, f64);

fn required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// Serde's plain `Option<Option<T>>` collapses absent and explicit null. Zod's
/// `.optional()` nullable fields keep those states distinct, so present values are wrapped
/// one level further while `default` supplies the absent state.
pub(crate) fn deserialize_optional_nullable<'de, D, T>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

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
#[serde(deny_unknown_fields)]
pub enum ControlTarget {
    #[serde(rename = "tree")]
    Tree { tree: TreeId },
    #[serde(rename = "task")]
    Task { tree: TreeId, task: TaskId },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
#[serde(deny_unknown_fields)]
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
    #[serde(deserialize_with = "required_option")]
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
    #[serde(deserialize_with = "required_option")]
    pub reply: Option<AnnotationReply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<ControlState>,
}

impl Annotation {
    pub fn validate(&self) -> TimelineResult<()> {
        validate_annotation_id(&self.id)?;
        match &self.target {
            AnnotationTarget::Tree { tree } => require_id(tree, "tree id")?,
            AnnotationTarget::Task { tree, task } => {
                require_id(tree, "tree id")?;
                require_id(task, "task id")?;
            }
            AnnotationTarget::Report { report } => require_id(report, "report id")?,
        }
        require_text(&self.text, "annotation text", 4000, 1)?;
        validate_timestamp(self.created_at, "createdAt")?;
        if matches!(self.target, AnnotationTarget::Report { .. }) && self.control.is_some() {
            return Err(super::error::invalid(
                "annotation",
                "Control requests address a task or tree",
            ));
        }
        if let Some(control) = &self.control {
            if let Some(outcome) = &control.outcome {
                if !outcome.at.is_finite() || outcome.at < 0.0 {
                    return Err(super::error::invalid(
                        "control outcome",
                        "expected a nonnegative time",
                    ));
                }
            }
        }
        if let Some(reply) = &self.reply {
            require_text(&reply.text, "reply text", 4000, 1)?;
            validate_timestamp(reply.created_at, "reply createdAt")?;
        }
        Ok(())
    }
}

impl Annotation {
    pub fn normalize(&mut self) {
        match &mut self.target {
            AnnotationTarget::Tree { tree } => *tree = tree.trim().to_owned(),
            AnnotationTarget::Task { tree, task } => {
                *tree = tree.trim().to_owned();
                *task = task.trim().to_owned();
            }
            AnnotationTarget::Report { report } => *report = report.trim().to_owned(),
        }
        self.text = self.text.trim().to_owned();
        if let Some(reply) = &mut self.reply {
            reply.text = reply.text.trim().to_owned();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRevision {
    #[serde(deserialize_with = "required_option")]
    pub parent: Option<TaskId>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    #[serde(rename = "progress")]
    pub progress: f64,
    #[serde(rename = "previousProgress", deserialize_with = "required_option")]
    pub previous_progress: Option<f64>,
    pub done: [f64; 2],
    pub weight: f64,
    pub note: String,
    pub details: String,
    #[serde(default)]
    pub priority: Option<Priority>,
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: TaskId,
    #[serde(deserialize_with = "required_option")]
    pub parent: Option<TaskId>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub done: [f64; 2],
    #[serde(rename = "timeShare")]
    pub time_share: f64,
    #[serde(deserialize_with = "required_option")]
    pub remaining: Option<f64>,
    pub mode: TaskMode,
    pub note: String,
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
        if let Some(parent) = &self.parent {
            require_id(parent, "parent task id")?;
        }
        require_text(&self.title, "task title", 120, 1)?;
        if utf16_len(&self.description) > 320
            || utf16_len(&self.note) > 400
            || utf16_len(&self.details) > 4000
        {
            return Err(super::error::invalid(
                "task",
                "description, note, or details exceeds its bound",
            ));
        }
        if !self.done[0].is_finite()
            || !self.done[1].is_finite()
            || self.done[1] <= 0.0
            || self.done[0] < 0.0
        {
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
        if !self.created_at.is_finite() || !self.updated_at.is_finite() {
            return Err(super::error::invalid(
                "task timestamps",
                "expected finite times",
            ));
        }
        Ok(())
    }
}

impl TaskRevision {
    pub fn normalize(&mut self) {
        if let Some(parent) = &mut self.parent {
            *parent = parent.trim().to_owned();
        }
        self.title = self.title.trim().to_owned();
    }

    pub fn validate(&self) -> TimelineResult<()> {
        if let Some(parent) = &self.parent {
            require_id(parent, "parent task id")?;
        }
        require_text(&self.title, "task title", 120, 1)?;
        if utf16_len(&self.description) > 320
            || utf16_len(&self.note) > 400
            || utf16_len(&self.details) > 4000
        {
            return Err(super::error::invalid(
                "task revision",
                "description, note, or details exceeds its bound",
            ));
        }
        if !(0.0..=1.0).contains(&self.progress)
            || self
                .previous_progress
                .is_some_and(|value| !(0.0..=1.0).contains(&value))
        {
            return Err(super::error::invalid(
                "progress",
                "expected progress between 0 and 1",
            ));
        }
        if !self.done[0].is_finite()
            || !self.done[1].is_finite()
            || self.done[0] < 0.0
            || self.done[1] <= 0.0
        {
            return Err(super::error::invalid(
                "done",
                "invalid completed/total units",
            ));
        }
        if self.weight <= 0.0 || !self.weight.is_finite() {
            return Err(super::error::invalid(
                "weight",
                "expected a positive finite number",
            ));
        }
        validate_timestamp(self.at, "revision at")?;
        Ok(())
    }
}

impl Task {
    /// Apply zod's trim pipeline recursively before validation or folding.
    pub fn normalize(&mut self) {
        self.id = self.id.trim().to_owned();
        if let Some(parent) = &mut self.parent {
            *parent = parent.trim().to_owned();
        }
        self.title = self.title.trim().to_owned();
        for revision in &mut self.history {
            revision.normalize();
        }
    }
}

/// Model-authored patch. `weight` in the public tool schema is translated to `time_share`
/// before this structure is built.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPatch {
    pub id: TaskId,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_nullable",
        skip_serializing_if = "Option::is_none"
    )]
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
    #[serde(
        default,
        deserialize_with = "deserialize_optional_nullable",
        skip_serializing_if = "Option::is_none"
    )]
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
    pub description: String,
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
        if utf16_len(&self.description) > 320 {
            return Err(super::error::invalid(
                "description",
                "at most 320 characters",
            ));
        }
        if !self.created_at.is_finite() {
            return Err(super::error::invalid("createdAt", "expected a finite time"));
        }
        if let Some(last) = self.last_task_update {
            validate_timestamp(last, "lastTaskUpdate")?;
        }
        for task in &self.tasks {
            task.validate()?;
            for revision in &task.history {
                revision.validate()?;
            }
        }
        Ok(())
    }

    pub fn normalize(&mut self) {
        self.id = self.id.trim().to_owned();
        self.title = self.title.trim().to_owned();
        for task in &mut self.tasks {
            task.normalize();
        }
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
    #[serde(deserialize_with = "required_option")]
    pub branch: Option<String>,
    pub at: f64,
    #[serde(rename = "previousAt", deserialize_with = "required_option")]
    pub previous_at: Option<f64>,
    pub before: f64,
    pub after: f64,
    pub total: u32,
    pub tasks: Vec<TaskReceiptItem>,
}

impl TaskReceipt {
    pub fn normalize(&mut self) {
        self.tree = self.tree.trim().to_owned();
        for task in &mut self.tasks {
            task.id = task.id.trim().to_owned();
        }
    }
}

/// Exact optional-nullable receipt field used by tree records and projection calls.
/// JSON `undefined` (property absent), explicit `null`, and a receipt object are three
/// distinct wire states in the TypeScript schema.
#[derive(Debug, Clone, PartialEq)]
pub enum NullableTaskReceipt {
    Undefined,
    Null,
    Value(TaskReceipt),
}

impl NullableTaskReceipt {
    pub fn is_undefined(&self) -> bool {
        matches!(self, Self::Undefined)
    }
    pub fn as_value(&self) -> Option<&TaskReceipt> {
        match self {
            Self::Value(value) => Some(value),
            Self::Null | Self::Undefined => None,
        }
    }

    pub fn as_value_mut(&mut self) -> Option<&mut TaskReceipt> {
        match self {
            Self::Value(value) => Some(value),
            Self::Null | Self::Undefined => None,
        }
    }
}

impl Default for NullableTaskReceipt {
    fn default() -> Self {
        Self::Undefined
    }
}

impl Serialize for NullableTaskReceipt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Undefined | Self::Null => serializer.serialize_none(),
            Self::Value(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for NullableTaskReceipt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(match Option::<TaskReceipt>::deserialize(deserializer)? {
            Some(value) => Self::Value(value),
            None => Self::Null,
        })
    }
}

impl From<Option<TaskReceipt>> for NullableTaskReceipt {
    fn from(value: Option<TaskReceipt>) -> Self {
        value.map_or(Self::Null, Self::Value)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub progress: Vec<String>,
    pub uncertainties: Vec<String>,
    #[serde(rename = "userActions")]
    pub user_actions: Vec<String>,
}

impl Summary {
    pub fn normalize(&mut self) {
        for row in self
            .progress
            .iter_mut()
            .chain(&mut self.uncertainties)
            .chain(&mut self.user_actions)
        {
            *row = row.trim().to_owned();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub start: f64,
    #[serde(rename = "olderWorkMs")]
    pub older_work_ms: f64,
    pub ranges: Vec<TimeRange>,
    #[serde(deserialize_with = "required_option")]
    pub open: Option<f64>,
}

impl Activity {
    pub fn validate(&self) -> TimelineResult<()> {
        if !self.start.is_finite() || !self.older_work_ms.is_finite() || self.older_work_ms < 0.0 {
            return Err(super::error::invalid(
                "activity",
                "expected finite timing and nonnegative older work",
            ));
        }
        for &(start, end) in &self.ranges {
            if !start.is_finite() || !end.is_finite() || end <= start {
                return Err(super::error::invalid(
                    "activity ranges",
                    "expected ranges with end greater than start",
                ));
            }
        }
        if self.open.is_some_and(|open| !open.is_finite()) {
            return Err(super::error::invalid(
                "activity open",
                "expected a finite time",
            ));
        }
        Ok(())
    }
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
        if let Some(created_at) = self.created_at {
            validate_timestamp(created_at, "report createdAt")?;
        }
        for child in &self.children {
            require_id(child, "report id")?;
        }
        if self
            .work_ms
            .is_some_and(|value| value < 0.0 || !value.is_finite())
        {
            return Err(super::error::invalid(
                "workMs",
                "expected a nonnegative finite number",
            ));
        }
        if self.level > 4 {
            return Err(super::error::invalid("level", "at most 4"));
        }
        if let Some(ranges) = &self.ranges {
            for &(start, end) in ranges {
                if !start.is_finite()
                    || !end.is_finite()
                    || end <= start
                    || start < self.start
                    || end > self.end
                {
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

impl IntervalReport {
    pub fn normalize(&mut self) {
        self.id = self.id.trim().to_owned();
        for child in &mut self.children {
            *child = child.trim().to_owned();
        }
        self.summary.normalize();
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineView {
    pub trees: Vec<Tree>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(rename = "activeTreeId", deserialize_with = "required_option")]
    pub active_tree_id: Option<TreeId>,
    pub reports: Vec<IntervalReport>,
    #[serde(deserialize_with = "required_option")]
    pub error: Option<String>,
}

impl TimelineView {
    pub fn validate(&self) -> TimelineResult<()> {
        for tree in &self.trees {
            tree.validate()?;
        }
        for annotation in &self.annotations {
            annotation.validate()?;
        }
        if let Some(tree) = &self.active_tree_id {
            require_id(tree, "tree id")?;
        }
        for report in &self.reports {
            report.validate()?;
        }
        Ok(())
    }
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
pub struct TreeRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
    pub tree: Tree,
    #[serde(default, skip_serializing_if = "NullableTaskReceipt::is_undefined")]
    pub receipt: NullableTaskReceipt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportContinuation {
    pub id: String,
    pub text: String,
}

impl ImportContinuation {
    pub fn validate(&self) -> TimelineResult<()> {
        validate_continuation(self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
    pub tree: Tree,
    #[serde(default, skip_serializing_if = "NullableTaskReceipt::is_undefined")]
    pub receipt: NullableTaskReceipt,
    pub annotations: Vec<Annotation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ImportContinuation>,
}

impl ImportRecord {
    pub fn validate(&self) -> TimelineResult<()> {
        validate_record(&TimelineRecord::Import(self.clone()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportReadyRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemovalRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "treeId")]
    pub tree_id: TreeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
pub struct AnnotationRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub annotation: Annotation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
pub struct DeliveryRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: AnnotationId,
    pub delivery: ControlDelivery,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriorityRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "treeId")]
    pub tree_id: TreeId,
    #[serde(rename = "taskId")]
    pub task_id: TaskId,
    #[serde(deserialize_with = "required_option")]
    pub priority: Option<Priority>,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub report: IntervalReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureRecord {
    pub version: u8,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: ReportId,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    let suffix: String = hex.chars().take(16).collect();
    format!("{kind}-{suffix}")
}

/// TypeScript's default argument is `randomUUID().replaceAll('-', '')`.
pub fn new_random_id(kind: &str) -> String {
    new_id(kind, &uuid::Uuid::new_v4().simple().to_string())
}

/// Parse and validate a typed record envelope. This is the Rust counterpart of the
/// zod schema map: malformed JSON, non-normalizable text, wrong shapes, and invalid
/// field bounds are refused before folding.
pub fn parse_record(type_name: &str, data: Value) -> Result<TimelineRecord, serde_json::Error> {
    fn invalid(message: impl std::fmt::Display) -> serde_json::Error {
        <serde_json::Error as serde::de::Error>::custom(message)
    }
    let mut record = match type_name {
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
        _ => return Err(invalid("unknown Timeline record type")),
    }?;
    normalize_record(&mut record);
    validate_record(&record).map_err(invalid)?;
    Ok(record)
}

fn normalize_receipt(receipt: &mut NullableTaskReceipt) {
    if let Some(value) = receipt.as_value_mut() {
        value.normalize();
    }
}

fn normalize_record(record: &mut TimelineRecord) {
    match record {
        TimelineRecord::Import(row) => {
            row.tree.normalize();
            normalize_receipt(&mut row.receipt);
            for annotation in &mut row.annotations {
                annotation.normalize();
            }
        }
        TimelineRecord::Tree(row) => {
            row.tree.normalize();
            normalize_receipt(&mut row.receipt);
        }
        TimelineRecord::Report(row) => row.report.normalize(),
        TimelineRecord::Annotation(row) => row.annotation.normalize(),
        TimelineRecord::Reply(row) => row.text = row.text.trim().to_owned(),
        TimelineRecord::Remove(row) => row.tree_id = row.tree_id.trim().to_owned(),
        TimelineRecord::Select(row) => row.tree_id = row.tree_id.trim().to_owned(),
        TimelineRecord::Priority(row) => {
            row.tree_id = row.tree_id.trim().to_owned();
            row.task_id = row.task_id.trim().to_owned();
        }
        TimelineRecord::Failure(row) => row.id = row.id.trim().to_owned(),
        TimelineRecord::Request(row) => row.id = row.id.trim().to_owned(),
        _ => {}
    }
}

fn validate_version(version: u8) -> TimelineResult<()> {
    if version == 1 {
        Ok(())
    } else {
        Err(super::error::invalid("version", "expected literal 1"))
    }
}

fn validate_uuid(value: &str) -> TimelineResult<()> {
    let valid = value.len() == 36
        && value.chars().enumerate().all(|(index, ch)| match index {
            8 | 13 | 18 | 23 => ch == '-',
            _ => ch.is_ascii_hexdigit(),
        });
    if valid {
        Ok(())
    } else {
        Err(super::error::invalid("id", "expected a UUID"))
    }
}

fn validate_receipt(receipt: &TaskReceipt) -> TimelineResult<()> {
    validate_version(receipt.version)?;
    require_id(&receipt.tree, "tree id")?;
    if receipt.title.is_empty() || utf16_len(&receipt.title) > 120 {
        return Err(super::error::invalid(
            "receipt title",
            "expected 1–120 characters",
        ));
    }
    if receipt
        .branch
        .as_ref()
        .is_some_and(|branch| branch.encode_utf16().count() > 120)
    {
        return Err(super::error::invalid("branch", "at most 120 characters"));
    }
    validate_timestamp(receipt.at, "receipt at")?;
    if let Some(previous) = receipt.previous_at {
        validate_timestamp(previous, "receipt previousAt")?;
    }
    if !(0.0..=1.0).contains(&receipt.before) || !(0.0..=1.0).contains(&receipt.after) {
        return Err(super::error::invalid(
            "receipt",
            "progress must stay between 0 and 1",
        ));
    }
    if receipt.total == 0
        || receipt.total > 1000
        || receipt.tasks.is_empty()
        || receipt.tasks.len() > 6
    {
        return Err(super::error::invalid(
            "receipt tasks",
            "expected 1–6 rows within total",
        ));
    }
    if (receipt.total as usize) < receipt.tasks.len() {
        return Err(super::error::invalid(
            "receipt tasks",
            "total must cover displayed tasks",
        ));
    }
    for task in &receipt.tasks {
        require_id(&task.id, "task id")?;
        if task.title.is_empty() || utf16_len(&task.title) > 120 {
            return Err(super::error::invalid(
                "task title",
                "expected 1–120 characters",
            ));
        }
        if task.note.encode_utf16().count() > 400 {
            return Err(super::error::invalid("note", "at most 400 characters"));
        }
        if !(0.0..=1.0).contains(&task.before) || !(0.0..=1.0).contains(&task.after) {
            return Err(super::error::invalid(
                "receipt task",
                "progress must stay between 0 and 1",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_receipt_for_state(receipt: &TaskReceipt) -> TimelineResult<()> {
    validate_receipt(receipt)
}

fn validate_continuation(continuation: &ImportContinuation) -> TimelineResult<()> {
    validate_uuid(&continuation.id)?;
    if continuation.text.is_empty() {
        Err(super::error::invalid(
            "continuation text",
            "expected at least 1 character",
        ))
    } else {
        Ok(())
    }
}

fn validate_record(record: &TimelineRecord) -> TimelineResult<()> {
    match record {
        TimelineRecord::Import(row) => {
            validate_version(row.version)?;
            row.tree.validate()?;
            if let Some(receipt) = row.receipt.as_value() {
                validate_receipt(receipt)?;
            }
            for annotation in &row.annotations {
                annotation.validate()?;
            }
            if row.prepared == Some(false) {
                return Err(super::error::invalid("prepared", "expected literal true"));
            }
            if let Some(continuation) = &row.continuation {
                validate_continuation(continuation)?;
            }
        }
        TimelineRecord::ImportReady(row) => validate_version(row.version)?,
        TimelineRecord::Remove(row) => {
            validate_version(row.version)?;
            require_id(&row.tree_id, "tree id")?;
        }
        TimelineRecord::Tree(row) => {
            validate_version(row.version)?;
            row.tree.validate()?;
            if let Some(receipt) = row.receipt.as_value() {
                validate_receipt(receipt)?;
            }
        }
        TimelineRecord::Select(row) => {
            validate_version(row.version)?;
            require_id(&row.tree_id, "tree id")?;
        }
        TimelineRecord::Report(row) => {
            validate_version(row.version)?;
            row.report.validate()?;
        }
        TimelineRecord::Annotation(row) => {
            validate_version(row.version)?;
            row.annotation.validate()?;
        }
        TimelineRecord::Reply(row) => {
            validate_version(row.version)?;
            validate_annotation_id(&row.id)?;
            require_text(&row.text, "reply text", 4000, 1)?;
            if !row.created_at.is_finite() || row.created_at < 0.0 {
                return Err(super::error::invalid(
                    "createdAt",
                    "expected a nonnegative number",
                ));
            }
        }
        TimelineRecord::Delivery(row) => {
            validate_version(row.version)?;
            validate_annotation_id(&row.id)?;
            if row.delivery == ControlDelivery::Sending {
                return Err(super::error::invalid(
                    "delivery",
                    "sending is not a durable delivery result",
                ));
            }
        }
        TimelineRecord::Priority(row) => {
            validate_version(row.version)?;
            require_id(&row.tree_id, "tree id")?;
            require_id(&row.task_id, "task id")?;
            if !row.created_at.is_finite() || row.created_at < 0.0 {
                return Err(super::error::invalid(
                    "createdAt",
                    "expected a nonnegative number",
                ));
            }
        }
        TimelineRecord::Request(row) => {
            validate_version(row.version)?;
            require_id(&row.id, "report id")?;
        }
        TimelineRecord::Failure(row) => {
            validate_version(row.version)?;
            require_id(&row.id, "report id")?;
        }
    }
    Ok(())
}
