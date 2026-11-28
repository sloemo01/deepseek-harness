//! Session projection and durable-record folding.
//!
//! This is the replay authority for Timeline state. Every mutation accepted by storage
//! is folded through these same functions, so live views, cold replay, import retry, and
//! validation cannot diverge.

use std::sync::Arc;

use super::error::{TimelineResult, invalid};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::controls::{control_targets_overlap, reconcile_control};
use super::periods::merge_ranges;
use super::policy::{HISTORY_MS, MAX_ANNOTATIONS, MINUTE_MS};
use super::records::*;
use super::tasks::record_task_history;

fn required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineCall {
    pub id: String,
    pub tree: TreeId,
    #[serde(default, skip_serializing_if = "NullableTaskReceipt::is_undefined")]
    pub receipt: NullableTaskReceipt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ImportContinuation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notified: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineState {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub inherited: u64,
    #[serde(rename = "hasTurn", default)]
    pub has_turn: bool,
    #[serde(rename = "toolCount")]
    pub tool_count: u64,
    pub covered: u64,
    #[serde(rename = "lastReportEnd")]
    pub last_report_end: f64,
    pub activity: Activity,
    #[serde(rename = "preparedImport", deserialize_with = "required_option")]
    pub prepared_import: Option<ImportRecord>,
    #[serde(default)]
    pub calls: Vec<TimelineCall>,
    pub view: TimelineView,
}

impl TimelineState {
    pub fn new(
        session_id: impl Into<String>,
        created_at: f64,
        inherited: u64,
        seeded: bool,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            inherited,
            has_turn: inherited > 0 || seeded,
            tool_count: 0,
            covered: 0,
            last_report_end: created_at,
            activity: Activity {
                start: created_at,
                older_work_ms: 0.0,
                ranges: vec![],
                open: None,
            },
            prepared_import: None,
            calls: vec![],
            view: TimelineView::default(),
        }
    }
}

/// Exact projection identity declared by the TypeScript oracle.
pub const TIMELINE_PROJECTION_KEY: &str = "timeline";
pub const TIMELINE_STATE_VERSION: u32 = 9;

/// Session header facts consumed by the projection initializer. The owning Session lane
/// supplies this narrow facade rather than Timeline depending on that lane's concrete type.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineSessionHeader {
    pub id: String,
    pub created_at: f64,
    pub is_seeded: bool,
}

/// Session-projection definition facade mirroring `ProjectionDefinition<'timeline', TimelineState>`.
/// It is deliberately value-like and platform-neutral: a cross-lane registry adapter owns
/// persistence checkpoints, replay scheduling, service registration, and disposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineProjection;

impl TimelineProjection {
    pub fn key(self) -> &'static str {
        TIMELINE_PROJECTION_KEY
    }

    pub fn state_version(self) -> u32 {
        TIMELINE_STATE_VERSION
    }

    /// Timeline's client projection is excluded from Session summaries (`summary: false`)
    /// and its whole value is exactly the current `TimelineView`.
    pub fn wire_summary(self) -> bool {
        false
    }

    pub fn wire_view<'a>(self, state: &'a TimelineState) -> &'a TimelineView {
        &state.view
    }

    pub fn init(self, header: &TimelineSessionHeader, inherited: u64) -> TimelineState {
        TimelineState::new(
            header.id.clone(),
            header.created_at,
            inherited,
            header.is_seeded,
        )
    }

    pub fn apply(self, state: &TimelineState, event: &TimelineSessionEvent) -> TimelineState {
        apply_session_event(state, event)
    }

    /// Deserialize, normalize, and validate recovery state exactly as `stateSchema.parse`.
    /// Unknown top-level object members are stripped by serde just as zod's non-strict object
    /// strips them; strict nested schemas still reject their own unknown members.
    pub fn parse_state(self, value: Value) -> Result<TimelineState, serde_json::Error> {
        let mut state: TimelineState = serde_json::from_value(value)?;
        if let Some(prepared) = &mut state.prepared_import {
            prepared.tree.normalize();
            if let Some(receipt) = prepared.receipt.as_value_mut() {
                receipt.normalize();
            }
            for annotation in &mut prepared.annotations {
                annotation.normalize();
            }
        }
        for call in &mut state.calls {
            call.tree = call.tree.trim().to_owned();
            if let Some(receipt) = call.receipt.as_value_mut() {
                receipt.normalize();
            }
        }
        for tree in &mut state.view.trees {
            tree.normalize();
        }
        if let Some(active) = &mut state.view.active_tree_id {
            *active = active.trim().to_owned();
        }
        for annotation in &mut state.view.annotations {
            annotation.normalize();
        }
        for report in &mut state.view.reports {
            report.normalize();
        }
        self.validate_state(&state)
            .map_err(|error| <serde_json::Error as serde::de::Error>::custom(error.to_string()))?;
        Ok(state)
    }

    /// Validate private recovery state at a durable/wire boundary. Serde already validates
    /// shape; this adds the numeric and collection invariants zod declares in `stateSchema`.
    pub fn validate_state(self, state: &TimelineState) -> TimelineResult<()> {
        if state.calls.len() > 64 {
            return Err(invalid(
                "timeline state",
                "calls must contain at most 64 entries",
            ));
        }
        if !state.last_report_end.is_finite() {
            return Err(invalid("timeline state", "lastReportEnd must be finite"));
        }
        if let Err(error) = state.activity.validate() {
            return Err(invalid("timeline state", error.to_string()));
        }
        if let Err(error) = state.view.validate() {
            return Err(invalid("timeline state", error.to_string()));
        }
        if let Some(prepared) = &state.prepared_import {
            if let Err(error) = prepared.validate() {
                return Err(invalid("timeline state", error.to_string()));
            }
        }
        for call in &state.calls {
            super::error::require_id(&call.tree, "tree id")?;
            if let Some(receipt) = call.receipt.as_value() {
                super::records::validate_receipt_for_state(receipt)?;
            }
            if let Some(continuation) = &call.continuation {
                if let Err(error) = continuation.validate() {
                    return Err(invalid("timeline state", error.to_string()));
                }
            }
            if call.notified.is_some_and(|notified| !notified) {
                return Err(invalid(
                    "timeline state",
                    "notified must be true when present",
                ));
            }
        }
        Ok(())
    }
}

/// Create the replay definition with key `timeline` and state version 9.
pub fn create_projection() -> TimelineProjection {
    TimelineProjection
}

/// Internal synchronous reader shared by Timeline tools and the scheduler.
pub trait TimelineReader: Send + Sync {
    fn state_of(&self, session_id: &str) -> TimelineState;
}

/// Cross-lane registration facade. The Session projection lane implements this trait by
/// registering the definition, replaying durable events/checkpoints, and returning its reader.
pub trait SessionProjectionRegistry {
    fn register_timeline_projection(
        &self,
        projection: TimelineProjection,
    ) -> Arc<dyn TimelineReader>;
}

/// Register the projection and expose the synchronous reader. Async shape mirrors the
/// TypeScript API even though the narrow Rust facade itself performs no I/O.
pub async fn register_projection<R: SessionProjectionRegistry + ?Sized>(
    registry: &R,
) -> Arc<dyn TimelineReader> {
    registry.register_timeline_projection(create_projection())
}

fn retain_activity(
    activity: &Activity,
    time: f64,
    covered_until: f64,
    base_saved: bool,
) -> Activity {
    let start = activity.start.max(time - HISTORY_MS);
    let mut older_work_ms = if base_saved {
        0.0
    } else {
        activity.older_work_ms
    };
    let mut ranges = vec![];
    for &(from, to) in &activity.ranges {
        older_work_ms += (to.min(start) - from.max(covered_until)).max(0.0);
        if to > start {
            ranges.push((from.max(start), to));
        }
    }
    Activity {
        start,
        older_work_ms,
        ranges,
        open: activity.open,
    }
}

/// Session events needed by this projection. The wire adapter maps Session v4 rows into
/// this narrow vocabulary; keeping it explicit avoids depending on the migration's core crate.
#[derive(Debug, Clone, PartialEq)]
pub enum TimelineSessionEvent {
    EndSeed {
        inherited: bool,
    },
    TurnStart {
        seq: u64,
        time: f64,
    },
    TurnEnd {
        seq: u64,
        time: f64,
    },
    ToolCall {
        seq: u64,
    },
    InboxInserted {
        seq: u64,
        ids: Vec<String>,
    },
    PluginRecord {
        seq: u64,
        type_name: String,
        data: Value,
    },
    Other {
        seq: u64,
    },
}

/// Apply one Session event in event order.
pub fn apply_session_event(state: &TimelineState, event: &TimelineSessionEvent) -> TimelineState {
    if let TimelineSessionEvent::EndSeed { inherited: true } = event {
        let annotations = state
            .view
            .annotations
            .iter()
            .filter(|note| {
                note.control.as_ref().is_none_or(|control| {
                    control.outcome.is_some()
                        && control
                            .outcome
                            .as_ref()
                            .is_some_and(|outcome| outcome.status != ControlOutcomeStatus::Answered)
                })
            })
            .cloned()
            .collect();
        let mut next = state.clone();
        next.calls.clear();
        next.prepared_import = None;
        next.view.annotations = annotations;
        return next;
    }
    let seq = match event {
        TimelineSessionEvent::TurnStart { seq, .. }
        | TimelineSessionEvent::TurnEnd { seq, .. }
        | TimelineSessionEvent::ToolCall { seq }
        | TimelineSessionEvent::PluginRecord { seq, .. }
        | TimelineSessionEvent::Other { seq } => Some(*seq),
        TimelineSessionEvent::EndSeed { .. } => None,
        TimelineSessionEvent::InboxInserted { seq, .. } => Some(*seq),
    };
    if seq.is_some_and(|seq| seq < state.inherited) {
        if let TimelineSessionEvent::PluginRecord {
            type_name, data, ..
        } = event
        {
            if type_name == "plugin:timeline/report" || type_name == "plugin:timeline/failure" {
                return state.clone();
            }
            let mut data = data.clone();
            if let Some(object) = data.as_object_mut() {
                object.insert("sessionId".into(), Value::String(state.session_id.clone()));
            }
            return fold_record_value(state, type_name, data).unwrap_or_else(|_| state.clone());
        }
        return state.clone();
    }
    match event {
        TimelineSessionEvent::TurnStart { time, .. } => {
            let mut next = state.clone();
            next.has_turn = true;
            next.activity.open = Some(*time);
            next
        }
        TimelineSessionEvent::TurnEnd { time, .. } => {
            let mut next = state.clone();
            if let Some(open) = next.activity.open.take() {
                next.activity.ranges =
                    merge_ranges(&[next.activity.ranges.clone(), vec![(open, *time)]].concat());
                next.activity =
                    retain_activity(&next.activity, *time, state.last_report_end, false);
            }
            next
        }
        TimelineSessionEvent::ToolCall { .. } => {
            let mut next = state.clone();
            next.tool_count += 1;
            next
        }
        TimelineSessionEvent::InboxInserted { ids, .. } => {
            let mut next = state.clone();
            let changed = next.calls.iter().any(|call| {
                call.continuation.as_ref().is_some_and(|continuation| {
                    call.notified != Some(true) && ids.contains(&continuation.id)
                })
            });
            if changed {
                for call in &mut next.calls {
                    if call
                        .continuation
                        .as_ref()
                        .is_some_and(|continuation| ids.contains(&continuation.id))
                    {
                        call.notified = Some(true);
                    }
                }
            }
            next
        }
        TimelineSessionEvent::PluginRecord {
            type_name, data, ..
        } => fold_record_value(state, type_name, data.clone()).unwrap_or_else(|_| state.clone()),
        _ => state.clone(),
    }
}

/// Parse then fold one record. Invalid or foreign data returns an error rather than a silent no-op.
pub fn fold_record_value(
    state: &TimelineState,
    type_name: &str,
    data: Value,
) -> Result<TimelineState, serde_json::Error> {
    let record = parse_record(type_name, data)?;
    Ok(fold_record(state, &record))
}

fn same_session<T: RecordSession>(state: &TimelineState, data: &T) -> bool {
    data.session_id() == state.session_id
}

trait RecordSession {
    fn session_id(&self) -> &str;
}
macro_rules! record_session {
    ($($t:ty),* $(,)?) => {
        $(impl RecordSession for $t { fn session_id(&self) -> &str { &self.session_id } })*
    };
}
record_session!(
    TreeRecord,
    ImportRecord,
    ImportReadyRecord,
    RemovalRecord,
    SelectionRecord,
    AnnotationRecord,
    ReplyRecord,
    DeliveryRecord,
    PriorityRecord,
    ReportRecord,
    FailureRecord,
    RequestRecord
);

/// TypeScript-compatible convenience reducer: invalid or foreign envelopes are a no-op,
/// not a panic or a partially applied mutation.
pub fn fold_record_data(state: &TimelineState, type_name: &str, data: Value) -> TimelineState {
    parse_record(type_name, data)
        .map_or_else(|_| state.clone(), |record| fold_record(state, &record))
}

/// Apply one validated change. A record that does not correspond to this state returns the
/// original state, matching zod `safeParse` + reducer semantics in the TypeScript oracle.
pub fn fold_record(state: &TimelineState, record: &TimelineRecord) -> TimelineState {
    match record {
        TimelineRecord::Import(data) => fold_import(state, data, false),
        TimelineRecord::ImportReady(marker) => {
            if !same_session(state, marker)
                || state
                    .prepared_import
                    .as_ref()
                    .is_none_or(|prepared| prepared.call_id != marker.call_id)
            {
                return state.clone();
            }
            let Some(data) = state.prepared_import.clone() else {
                return state.clone();
            };
            fold_import(state, &data, true)
        }
        TimelineRecord::Remove(data) => {
            if !same_session(state, data) {
                return state.clone();
            }
            let Some(index) = state
                .view
                .trees
                .iter()
                .position(|tree| tree.id == data.tree_id)
            else {
                return state.clone();
            };
            let mut next = state.clone();
            next.view.trees.retain(|tree| tree.id != data.tree_id);
            if next.view.active_tree_id.as_deref() == Some(data.tree_id.as_str()) {
                next.view.active_tree_id = next
                    .view
                    .trees
                    .get(index)
                    .or_else(|| next.view.trees.last())
                    .map(|tree| tree.id.clone());
            }
            next.view.annotations.retain(|note| match &note.target {
                AnnotationTarget::Report { .. } => true,
                AnnotationTarget::Tree { tree } => tree != &data.tree_id,
                AnnotationTarget::Task { tree, .. } => tree != &data.tree_id,
            });
            next
        }
        TimelineRecord::Annotation(data) => {
            if !same_session(state, data) || data.annotation.reply.is_some() {
                return state.clone();
            }
            if data.annotation.control.as_ref().is_some_and(|control| {
                control.delivery != ControlDelivery::Sending || control.outcome.is_some()
            }) {
                return state.clone();
            }
            let exists = match &data.annotation.target {
                AnnotationTarget::Report { report } => {
                    state.view.reports.iter().any(|row| row.id == *report)
                }
                AnnotationTarget::Tree { tree } => {
                    state.view.trees.iter().any(|row| row.id == *tree)
                }
                AnnotationTarget::Task { tree, task } => state.view.trees.iter().any(|row| {
                    row.id == *tree
                        && row.tasks.iter().any(|task_row| {
                            task_row.id == *task && task_row.status != TaskStatus::Retired
                        })
                }),
            };
            if !exists
                || state.view.annotations.len() >= MAX_ANNOTATIONS
                || state
                    .view
                    .annotations
                    .iter()
                    .any(|annotation| annotation.id == data.annotation.id)
            {
                return state.clone();
            }
            let annotation = reconcile_control(
                &data.annotation,
                &state.view.trees,
                data.annotation.created_at,
            );
            let mut annotations = state.view.annotations.clone();
            for item in &mut annotations {
                let should_supersede = annotation.control.is_some()
                    && item.control.as_ref().is_some_and(|control| {
                        control.outcome.is_none()
                            || control.outcome.as_ref().is_some_and(|outcome| {
                                outcome.status == ControlOutcomeStatus::Answered
                            })
                    })
                    && control_targets_overlap(&item.target, &annotation.target, &state.view.trees);
                if should_supersede {
                    if let Some(control) = &mut item.control {
                        control.outcome = Some(ControlOutcome {
                            status: ControlOutcomeStatus::Superseded,
                            at: annotation.created_at,
                        });
                    }
                }
            }
            annotations.push(annotation);
            let mut next = state.clone();
            next.view.annotations = annotations;
            next
        }
        TimelineRecord::Delivery(data) => {
            if !same_session(state, data) {
                return state.clone();
            }
            let Some(existing) = state
                .view
                .annotations
                .iter()
                .find(|item| item.id == data.id)
            else {
                return state.clone();
            };
            if existing
                .control
                .as_ref()
                .is_none_or(|control| control.delivery != ControlDelivery::Sending)
            {
                return state.clone();
            }
            let mut next = state.clone();
            for item in &mut next.view.annotations {
                if item.id == data.id {
                    if let Some(control) = &mut item.control {
                        control.delivery = data.delivery;
                    }
                }
            }
            next
        }
        TimelineRecord::Reply(data) => {
            if !same_session(state, data) {
                return state.clone();
            }
            let Some(existing) = state
                .view
                .annotations
                .iter()
                .find(|item| item.id == data.id)
            else {
                return state.clone();
            };
            if existing.reply.is_some() {
                return state.clone();
            }
            let mut next = state.clone();
            for item in &mut next.view.annotations {
                if item.id == data.id {
                    item.reply = Some(AnnotationReply {
                        text: data.text.clone(),
                        created_at: data.created_at,
                    });
                    if let Some(control) = &mut item.control {
                        if control.outcome.is_none() {
                            control.outcome = Some(ControlOutcome {
                                status: ControlOutcomeStatus::Answered,
                                at: data.created_at,
                            });
                        }
                    }
                    *item = reconcile_control(item, &state.view.trees, data.created_at);
                }
            }
            next
        }
        TimelineRecord::Priority(data) => {
            if !same_session(state, data) {
                return state.clone();
            }
            let Some(tree) = state.view.trees.iter().find(|tree| tree.id == data.tree_id) else {
                return state.clone();
            };
            let Some(task) = tree.tasks.iter().find(|task| task.id == data.task_id) else {
                return state.clone();
            };
            if task.status == TaskStatus::Retired {
                return state.clone();
            }
            let mut next = state.clone();
            for tree in &mut next.view.trees {
                if tree.id != data.tree_id {
                    continue;
                }
                let updated: Vec<Task> = tree
                    .tasks
                    .iter()
                    .map(|item| {
                        let mut item = item.clone();
                        if item.id == data.task_id {
                            item.priority = data.priority;
                            item.updated_at = data.created_at;
                        }
                        item
                    })
                    .collect();
                tree.tasks = record_task_history(&tree.tasks, &updated, data.created_at);
            }
            next
        }
        TimelineRecord::Tree(data) => {
            if !same_session(state, data) {
                return state.clone();
            }
            apply_tree(state, data, None)
        }
        TimelineRecord::Select(data) => {
            if !same_session(state, data)
                || !state.view.trees.iter().any(|tree| tree.id == data.tree_id)
            {
                return state.clone();
            }
            let mut next = state.clone();
            next.calls.retain(|call| call.id != data.call_id);
            next.calls.push(TimelineCall {
                id: data.call_id.clone(),
                tree: data.tree_id.clone(),
                receipt: NullableTaskReceipt::Undefined,
                continuation: None,
                notified: None,
            });
            next.calls = next.calls.split_off(next.calls.len().saturating_sub(64));
            next.view.active_tree_id = Some(data.tree_id.clone());
            next
        }
        TimelineRecord::Report(data) => {
            if !same_session(state, data)
                || data.report.end < data.report.start
                || data.report.validate().is_err()
            {
                return state.clone();
            }
            let report = &data.report;
            let newest_end = state.last_report_end.max(report.end);
            let cutoff = newest_end - HISTORY_MS;
            let last_report_end = if report.level == 0 {
                newest_end
            } else {
                state.last_report_end
            };
            let limit = 5 * (HISTORY_MS / MINUTE_MS).ceil() as usize;
            let mut reports: Vec<IntervalReport> = state
                .view
                .reports
                .iter()
                .filter(|item| item.id != report.id && item.end >= cutoff)
                .cloned()
                .collect();
            reports.push(report.clone());
            if reports.len() > limit {
                reports.drain(0..reports.len() - limit);
            }
            let ids: Option<std::collections::HashSet<&str>> = if reports.len()
                <= state.view.reports.len()
                && state
                    .view
                    .annotations
                    .iter()
                    .any(|note| matches!(note.target, AnnotationTarget::Report { .. }))
            {
                Some(reports.iter().map(|item| item.id.as_str()).collect())
            } else {
                None
            };
            let mut next = state.clone();
            if report.level == 0 {
                next.covered = next.covered.max(next.tool_count.min(report.covered));
            }
            next.last_report_end = last_report_end;
            next.activity = retain_activity(
                &next.activity,
                newest_end,
                last_report_end,
                report.level == 0 && report.end >= next.activity.start,
            );
            next.view.error = None;
            next.view
                .annotations
                .retain(|note| match (&note.target, &ids) {
                    (AnnotationTarget::Report { report }, Some(ids)) => {
                        ids.contains(report.as_str())
                    }
                    _ => true,
                });
            next.view.reports = reports;
            next
        }
        TimelineRecord::Failure(data) => {
            if !same_session(state, data) {
                return state.clone();
            }
            let mut next = state.clone();
            next.view.error = Some(data.message.clone());
            next
        }
        TimelineRecord::Request(_) => state.clone(),
    }
}

fn fold_import(state: &TimelineState, data: &ImportRecord, ready: bool) -> TimelineState {
    if !same_session(state, data)
        || state.view.annotations.len() + data.annotations.len() > MAX_ANNOTATIONS
    {
        return state.clone();
    }
    let mut ids: std::collections::HashSet<&str> = state
        .view
        .annotations
        .iter()
        .map(|note| note.id.as_str())
        .collect();
    for note in &data.annotations {
        let valid_target = match &note.target {
            AnnotationTarget::Tree { tree } => tree == &data.tree.id,
            AnnotationTarget::Task { tree, task } => {
                tree == &data.tree.id && data.tree.tasks.iter().any(|row| row.id == *task)
            }
            AnnotationTarget::Report { .. } => false,
        };
        if ids.contains(note.id.as_str()) || note.control.is_some() || !valid_target {
            return state.clone();
        }
        ids.insert(&note.id);
    }
    if !ready && data.prepared == Some(true) {
        let mut next = state.clone();
        next.prepared_import = Some(data.clone());
        return next;
    }
    let tree_record = TreeRecord {
        version: data.version,
        session_id: data.session_id.clone(),
        call_id: data.call_id.clone(),
        tree: data.tree.clone(),
        receipt: data.receipt.clone(),
    };
    let mut next = apply_tree(state, &tree_record, Some(data));
    if ready {
        next.prepared_import = None;
    }
    next.view.annotations.extend(data.annotations.clone());
    next
}

fn apply_tree(
    state: &TimelineState,
    data: &TreeRecord,
    imported: Option<&ImportRecord>,
) -> TimelineState {
    let before = state.view.trees.iter().find(|tree| tree.id == data.tree.id);
    let at = data
        .tree
        .tasks
        .iter()
        .map(|task| task.updated_at)
        .fold(data.tree.created_at, f64::max);
    let tree = if imported.is_none() {
        let mut tree = data.tree.clone();
        tree.tasks = record_task_history(
            &before.map(|tree| tree.tasks.clone()).unwrap_or_default(),
            &data.tree.tasks,
            at,
        );
        tree
    } else {
        before.cloned().unwrap_or_else(|| data.tree.clone())
    };
    let mut next = state.clone();
    if before.is_some() {
        for row in &mut next.view.trees {
            if row.id == tree.id {
                *row = tree.clone();
            }
        }
    } else {
        next.view.trees.push(tree.clone());
    }
    next.calls.retain(|call| call.id != data.call_id);
    next.calls.push(TimelineCall {
        id: data.call_id.clone(),
        tree: data.tree.id.clone(),
        receipt: data.receipt.clone(),
        continuation: imported.and_then(|data| data.continuation.clone()),
        notified: None,
    });
    next.calls = next.calls.split_off(next.calls.len().saturating_sub(64));
    next.view.active_tree_id = Some(data.tree.id.clone());
    for item in &mut next.view.annotations {
        let belongs = match &item.target {
            AnnotationTarget::Tree { tree: id } => id == &data.tree.id,
            AnnotationTarget::Task { tree: id, .. } => id == &data.tree.id,
            AnnotationTarget::Report { .. } => false,
        };
        if belongs {
            *item = reconcile_control(item, &next.view.trees, at);
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state() -> TimelineState {
        TimelineState::new("session", 0.0, 0, false)
    }

    fn empty_tree() -> Value {
        json!({"id":"plan","title":"Plan","description":"","tasks":[],"createdAt":1.0})
    }

    fn tree_record() -> Value {
        json!({"version":1,"sessionId":"session","callId":"call","tree":empty_tree()})
    }

    #[test]
    fn invalid_records_are_noops_and_valid_tree_selects_active_plan() {
        let initial = state();
        assert_eq!(
            fold_record_data(&initial, "plugin:timeline/tree", Value::Null),
            initial
        );
        let next = fold_record_data(&initial, "plugin:timeline/tree", tree_record());
        assert_eq!(next.view.active_tree_id.as_deref(), Some("plan"));
        assert_eq!(next.view.trees.len(), 1);
        assert_eq!(next.calls[0].receipt, NullableTaskReceipt::Undefined);
    }

    #[test]
    fn explicit_null_receipt_is_distinct_from_an_absent_receipt() {
        let initial = state();
        let mut record = tree_record();
        record["receipt"] = Value::Null;
        let next = fold_record_data(&initial, "plugin:timeline/tree", record);
        assert_eq!(next.calls[0].receipt, NullableTaskReceipt::Null);
        let serialized = serde_json::to_value(&next.calls[0]).unwrap();
        assert!(serialized.get("receipt").is_some());
    }

    #[test]
    fn prepared_import_validates_annotations_before_staging() {
        let initial = state();
        let bad = json!({
            "version":1,"sessionId":"session","callId":"import","tree":empty_tree(),
            "annotations":[{"id":"note-0000000000000001","target":{"kind":"tree","tree":"other"},"text":"Bad","createdAt":1,"reply":null}],
            "prepared":true
        });
        assert_eq!(
            fold_record_data(&initial, "plugin:timeline/import", bad),
            initial
        );
        let good = json!({
            "version":1,"sessionId":"session","callId":"import","tree":empty_tree(),
            "annotations":[{"id":"note-0000000000000001","target":{"kind":"tree","tree":"plan"},"text":"Note","createdAt":1,"reply":null}],
            "prepared":true
        });
        let prepared = fold_record_data(&initial, "plugin:timeline/import", good);
        assert!(prepared.prepared_import.is_some());
        assert!(prepared.view.trees.is_empty());
        let published = fold_record_data(
            &prepared,
            "plugin:timeline/import-ready",
            json!({"version":1,"sessionId":"session","callId":"import"}),
        );
        assert!(published.prepared_import.is_none());
        assert_eq!(published.view.trees.len(), 1);
        assert_eq!(published.view.annotations.len(), 1);
    }

    #[test]
    fn report_validation_bounds_timestamps_but_allows_empty_interval() {
        let with_tree = fold_record_data(&state(), "plugin:timeline/tree", tree_record());
        let report = json!({
            "id":"report-1","level":0,"start":10.0,"end":10.0,"createdAt":10.0,
            "policy":"[60000]","children":[],"source":"no-activity","toolCount":0,"covered":0,"contextSeq":0,
            "summary":{"progress":["No activity."],"uncertainties":[],"userActions":[]}
        });
        let next = fold_record_data(
            &with_tree,
            "plugin:timeline/report",
            json!({"version":1,"sessionId":"session","report":report}),
        );
        assert_eq!(next.view.reports.len(), 1);
        let mut damaged = next.view.reports[0].clone();
        damaged.created_at = Some(9_007_199_254_740_991.0);
        let data = json!({"version":1,"sessionId":"session","report":damaged});
        assert_eq!(
            fold_record_data(&next, "plugin:timeline/report", data),
            next
        );
    }

    #[test]
    fn turn_brackets_do_not_count_downtime_and_inherited_inbox_is_skipped() {
        let mut current = TimelineState::new("session", 10000.0, 2, false);
        current = apply_session_event(
            &current,
            &TimelineSessionEvent::TurnStart { seq: 0, time: 0.0 },
        );
        current = apply_session_event(
            &current,
            &TimelineSessionEvent::TurnEnd {
                seq: 1,
                time: 1000.0,
            },
        );
        current = apply_session_event(
            &current,
            &TimelineSessionEvent::TurnStart {
                seq: 2,
                time: 20000.0,
            },
        );
        current = apply_session_event(
            &current,
            &TimelineSessionEvent::TurnEnd {
                seq: 3,
                time: 80000.0,
            },
        );
        assert_eq!(current.activity.ranges, vec![(20000.0, 80000.0)]);
        let unchanged = apply_session_event(
            &current,
            &TimelineSessionEvent::InboxInserted {
                seq: 1,
                ids: vec!["x".into()],
            },
        );
        assert_eq!(unchanged, current);
    }
}
