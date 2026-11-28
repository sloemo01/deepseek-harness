//! Pending-inbox projection, editing, steering, and cancellation semantics.
//!
//! The state machine mirrors the Session Controller's `updateQueue` and
//! `cancel` contracts exactly at the client boundary. Transport and agent
//! ownership stay outside this value type; callers supply the live running and
//! ownership facts with each operation.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u115a::model::ContentBlock;
use crate::units::u116c::framework::SessionEventLike;

/// Inbox lane owned by the Agent Loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueueLane {
    NextStep,
    NextTurn,
}

impl QueueLane {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NextStep => "next-step",
            Self::NextTurn => "next-turn",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "next-step" => Some(Self::NextStep),
            "next-turn" => Some(Self::NextTurn),
            _ => None,
        }
    }
}

/// Pending user-owned message occurrence. Durable inbox splices carry complete
/// messages; queue editing must therefore retain content, not only identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessage {
    pub id: String,
    #[serde(default)]
    pub content: Vec<ContentBlock>,
    #[serde(default)]
    pub source: Value,
}

impl QueuedMessage {
    pub fn from_value(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str()?.to_owned();
        let content = value
            .get("content")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value::<ContentBlock>(item.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id,
            content,
            source: value.get("source").cloned().unwrap_or(Value::Null),
        })
    }

    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(ContentBlock::as_text)
            .collect::<Vec<_>>()
            .join("")
    }
}

/// Bounded memory policy for the client-side queue projection. The Session
/// remains authoritative; this projection is a render cache and must not be an
/// unbounded copy of user-controlled content. Defaults are far above ordinary
/// interaction while capping a corrupt or hostile stream near one MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueMemoryBudget {
    pub max_messages: usize,
    pub max_bytes: usize,
}

pub const DEFAULT_QUEUE_MEMORY_BUDGET: QueueMemoryBudget = QueueMemoryBudget {
    max_messages: 256,
    max_bytes: 1024 * 1024,
};

impl Default for QueueMemoryBudget {
    fn default() -> Self {
        DEFAULT_QUEUE_MEMORY_BUDGET
    }
}

/// Memory accounting for the bounded projection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueMemoryReport {
    pub messages: usize,
    pub bytes: usize,
    pub dropped_messages: usize,
}

fn queued_message_bytes(message: &QueuedMessage) -> usize {
    message.id.len()
        + message.source.to_string().len()
        + message
            .content
            .iter()
            .map(|block| match block {
                ContentBlock::Text { text } => text.len(),
                other => serde_json::to_string(other).map_or(0, |json| json.len()),
            })
            .sum::<usize>()
}

fn lane_bytes(messages: &[Rc<QueuedMessage>]) -> usize {
    messages
        .iter()
        .map(|message| queued_message_bytes(message))
        .sum()
}

/// Client projection of both pending inbox lanes.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingQueueProjection {
    pub next_step: Vec<Rc<QueuedMessage>>,
    pub next_turn: Vec<Rc<QueuedMessage>>,
    pub budget: QueueMemoryBudget,
    dropped_messages: usize,
}

impl Default for PendingQueueProjection {
    fn default() -> Self {
        Self {
            next_step: Vec::new(),
            next_turn: Vec::new(),
            budget: QueueMemoryBudget::default(),
            dropped_messages: 0,
        }
    }
}

fn js_start(start: i64, len: usize) -> usize {
    if start < 0 {
        len.saturating_sub((-start) as usize)
    } else {
        (start as usize).min(len)
    }
}

fn splice<T: Clone>(
    items: &mut Vec<T>,
    start: i64,
    removed_count: usize,
    inserted: &[T],
) -> Vec<T> {
    let start = js_start(start, items.len());
    let end = start.saturating_add(removed_count).min(items.len());
    let removed = items[start..end].to_vec();
    let mut tail = items.split_off(start);
    drop(tail.drain(..end - start));
    items.extend(inserted.iter().cloned());
    items.append(&mut tail);
    removed
}

impl PendingQueueProjection {
    /// Apply one durable `agent/inbox/spliced` event. Unknown targets and other
    /// events are ignored because merge-extensible Session events must replay safely.
    pub fn apply_event(&mut self, event: &SessionEventLike) -> bool {
        if event.event_type != "agent/inbox/spliced" {
            return false;
        }
        let Some(lane) = event.data_str("target").and_then(QueueLane::parse) else {
            return false;
        };
        let start = event.data.get("start").and_then(Value::as_i64).unwrap_or(0);
        let removed_count = event
            .data
            .get("removedCount")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let inserted = event
            .data
            .get("inserted")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(QueuedMessage::from_value)
                    .map(Rc::new)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let target = match lane {
            QueueLane::NextStep => &mut self.next_step,
            QueueLane::NextTurn => &mut self.next_turn,
        };
        splice(target, start, removed_count, &inserted);
        self.enforce_memory_budget();
        true
    }

    pub fn replay<'a>(&mut self, events: impl IntoIterator<Item = &'a SessionEventLike>) {
        for event in events {
            self.apply_event(event);
        }
    }

    /// Current memory accounting. `bytes` is a deterministic upper-bound style
    /// render-cache measure: ids, serialized source metadata, and text/content bytes.
    pub fn memory_report(&self) -> QueueMemoryReport {
        QueueMemoryReport {
            messages: self.len(),
            bytes: lane_bytes(&self.next_step) + lane_bytes(&self.next_turn),
            dropped_messages: self.dropped_messages,
        }
    }

    /// Drop oldest rendered rows when a corrupt/hostile replay exceeds the
    /// explicit cache budget. The durable inbox is unchanged; replaying the log
    /// rebuilds the bounded projection deterministically.
    pub fn enforce_memory_budget(&mut self) {
        while self.len() > self.budget.max_messages {
            if !self.next_step.is_empty() {
                self.next_step.remove(0);
            } else if !self.next_turn.is_empty() {
                self.next_turn.remove(0);
            } else {
                break;
            }
            self.dropped_messages += 1;
        }
        while lane_bytes(&self.next_step) + lane_bytes(&self.next_turn) > self.budget.max_bytes {
            if !self.next_step.is_empty() {
                self.next_step.remove(0);
            } else if !self.next_turn.is_empty() {
                self.next_turn.remove(0);
            } else {
                break;
            }
            self.dropped_messages += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.next_step.len() + self.next_turn.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn find(&self, item_id: &str) -> Option<(QueueLane, usize, &QueuedMessage)> {
        if let Some(index) = self
            .next_turn
            .iter()
            .position(|message| message.id == item_id)
        {
            return Some((QueueLane::NextTurn, index, &self.next_turn[index]));
        }
        if let Some(index) = self
            .next_step
            .iter()
            .position(|message| message.id == item_id)
        {
            return Some((QueueLane::NextStep, index, &self.next_step[index]));
        }
        None
    }
}

/// User-requested mutation of one still-pending queue occurrence.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueAction {
    Edit { content: Vec<ContentBlock> },
    Remove,
    Steer,
}

/// Stable Remote-style queue failure projected for controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueError {
    pub code: &'static str,
    pub message: String,
    pub item_id: Option<String>,
    pub reason: Option<&'static str>,
}

impl QueueError {
    fn item_not_found(item_id: &str) -> Self {
        Self {
            code: "session/queue-item-not-found",
            message: "queued item is no longer pending".into(),
            item_id: Some(item_id.into()),
            reason: None,
        }
    }
}

/// Facts supplied by the owning session adapter at the moment of mutation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueOperationFacts {
    pub running: bool,
    /// Whether a non-continuable or externally owned subagent blocks ordinary control.
    pub externally_owned_subagent: bool,
}

/// Mutation applied locally after validation. `Steered` carries the complete
/// occurrence so the session adapter can pass it to the agent steering lane.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueMutationEffect {
    Edited {
        lane: QueueLane,
        item_id: String,
    },
    Removed {
        lane: QueueLane,
        message: Rc<QueuedMessage>,
    },
    Steered {
        message: Rc<QueuedMessage>,
    },
}

/// Whether prompt content carries non-whitespace text or an attachment. This is
/// the exact shared Session Controller predicate at the queue-edit boundary.
pub fn has_prompt_content(content: &[ContentBlock]) -> bool {
    content.iter().any(|part| match part {
        ContentBlock::Text { text } => !text.trim().is_empty(),
        _ => true,
    })
}

fn lane_items_mut(
    queue: &mut PendingQueueProjection,
    lane: QueueLane,
) -> &mut Vec<Rc<QueuedMessage>> {
    match lane {
        QueueLane::NextStep => &mut queue.next_step,
        QueueLane::NextTurn => &mut queue.next_turn,
    }
}

/// Validate and apply one queue mutation. Edit accepts text-only nonblank
/// content; steering is available only for a next-turn item while the ordinary
/// agent is running. Removal preserves the source so upload receipts can be retired.
pub fn apply_queue_action(
    queue: &mut PendingQueueProjection,
    item_id: &str,
    action: QueueAction,
    facts: QueueOperationFacts,
) -> Result<QueueMutationEffect, QueueError> {
    if facts.externally_owned_subagent {
        return Err(QueueError {
            code: "session/subagent-owned",
            message: "session is controlled by its owning agent".into(),
            item_id: Some(item_id.into()),
            reason: None,
        });
    }
    if let QueueAction::Edit { content } = &action {
        if content.iter().any(|block| block.as_text().is_none()) {
            return Err(QueueError {
                code: "session/attachment-invalid",
                message: "queue edits accept text content only".into(),
                item_id: None,
                reason: Some("QUEUE_EDIT_NON_TEXT"),
            });
        }
        if !has_prompt_content(content) {
            return Err(QueueError {
                code: "gateway/bad-request",
                message: "queue edit content must include non-whitespace text".into(),
                item_id: None,
                reason: None,
            });
        }
    }
    let Some((lane, index, _)) = queue.find(item_id) else {
        return Err(QueueError::item_not_found(item_id));
    };
    if action == QueueAction::Steer && (lane != QueueLane::NextTurn || !facts.running) {
        return Err(QueueError {
            code: "session/steer-unavailable",
            message: "current turn no longer accepts steering".into(),
            item_id: Some(item_id.into()),
            reason: None,
        });
    }
    match action {
        QueueAction::Edit { content } => {
            let items = lane_items_mut(queue, lane);
            let existing = items[index].as_ref().clone();
            items[index] = Rc::new(QueuedMessage {
                content,
                ..existing
            });
            Ok(QueueMutationEffect::Edited {
                lane,
                item_id: item_id.into(),
            })
        }
        QueueAction::Remove => {
            let message = lane_items_mut(queue, lane).remove(index);
            Ok(QueueMutationEffect::Removed { lane, message })
        }
        QueueAction::Steer => {
            let message = lane_items_mut(queue, lane).remove(index);
            Ok(QueueMutationEffect::Steered { message })
        }
    }
}

/// User cancellation acknowledgement and retained-inbox guarantee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CancellationSemantics {
    pub accepted: bool,
    pub keep_inbox: bool,
}

/// Cancellation is deliberately narrow: it never discards queued input. The
/// session adapter owns attachment/subagent authorization before calling this.
pub fn user_cancellation_semantics() -> CancellationSemantics {
    CancellationSemantics {
        accepted: true,
        keep_inbox: true,
    }
}

/// Component-local queue row editing state. It deliberately has no transport:
/// a commit is one validated mutation request and concurrency remains with the
/// session adapter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueEditDraft {
    pub item_id: Option<String>,
    pub text: String,
}

impl QueueEditDraft {
    pub fn begin(&mut self, message: &QueuedMessage) {
        self.item_id = Some(message.id.clone());
        self.text = message.text();
    }

    pub fn cancel(&mut self) {
        self.item_id = None;
        self.text.clear();
    }

    /// Produce the exact content payload for a commit, or `None` when blank.
    pub fn commit_content(&self) -> Option<Vec<ContentBlock>> {
        self.item_id.as_ref()?;
        let text = self.text.clone();
        let content = vec![ContentBlock::text(text)];
        has_prompt_content(&content).then_some(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(id: &str, text: &str) -> QueuedMessage {
        QueuedMessage {
            id: id.into(),
            content: vec![ContentBlock::text(text)],
            source: json!({"kind":"user"}),
        }
    }

    fn splice_event(
        target: &str,
        start: i64,
        removed: u64,
        inserted: Vec<Value>,
    ) -> SessionEventLike {
        SessionEventLike::new(
            "agent/inbox/spliced",
            1,
            1,
            json!({"target":target,"start":start,"removedCount":removed,"inserted":inserted}),
        )
    }

    #[test]
    fn inbox_projection_replays_complete_message_splices() {
        let mut queue = PendingQueueProjection::default();
        queue.apply_event(&splice_event(
            "next-turn",
            0,
            0,
            vec![
                json!({"id":"a","content":[{"type":"text","text":"one"}],"source":{"kind":"user"}}),
            ],
        ));
        queue.apply_event(&splice_event(
            "next-turn",
            -1,
            0,
            vec![
                json!({"id":"b","content":[{"type":"text","text":"two"}],"source":{"kind":"user"}}),
            ],
        ));
        assert_eq!(queue.next_turn[0].id, "b");
        assert_eq!(queue.next_turn[1].id, "a");
        assert_eq!(queue.next_turn[0].text(), "two");
    }

    #[test]
    fn edit_is_text_only_nonblank_and_preserves_source() {
        let mut queue = PendingQueueProjection {
            next_turn: vec![Rc::new(message("q", "old"))],
            next_step: Vec::new(),
            ..PendingQueueProjection::default()
        };
        let effect = apply_queue_action(
            &mut queue,
            "q",
            QueueAction::Edit {
                content: vec![ContentBlock::text(" new ")],
            },
            QueueOperationFacts::default(),
        )
        .unwrap();
        assert!(matches!(effect, QueueMutationEffect::Edited { .. }));
        assert_eq!(queue.next_turn[0].text(), " new ");
        assert!(
            apply_queue_action(
                &mut queue,
                "q",
                QueueAction::Edit {
                    content: vec![ContentBlock::text("   ")]
                },
                QueueOperationFacts::default(),
            )
            .is_err()
        );
    }

    #[test]
    fn steer_requires_next_turn_and_running() {
        let mut queue = PendingQueueProjection {
            next_turn: vec![Rc::new(message("turn", "turn"))],
            next_step: vec![Rc::new(message("step", "step"))],
            ..PendingQueueProjection::default()
        };
        assert!(
            apply_queue_action(
                &mut queue,
                "step",
                QueueAction::Steer,
                QueueOperationFacts {
                    running: true,
                    externally_owned_subagent: false
                }
            )
            .is_err()
        );
        assert!(
            apply_queue_action(
                &mut queue,
                "turn",
                QueueAction::Steer,
                QueueOperationFacts::default()
            )
            .is_err()
        );
        let effect = apply_queue_action(
            &mut queue,
            "turn",
            QueueAction::Steer,
            QueueOperationFacts {
                running: true,
                externally_owned_subagent: false,
            },
        )
        .unwrap();
        assert!(matches!(effect, QueueMutationEffect::Steered { .. }));
        assert!(queue.next_turn.is_empty());
    }

    #[test]
    fn cancellation_keeps_inbox() {
        let semantics = user_cancellation_semantics();
        assert!(semantics.accepted);
        assert!(semantics.keep_inbox);
    }
    #[test]
    fn queue_projection_is_explicitly_memory_bounded() {
        let mut queue = PendingQueueProjection {
            budget: QueueMemoryBudget {
                max_messages: 2,
                max_bytes: 1024,
            },
            ..PendingQueueProjection::default()
        };
        for id in ["a", "b", "c"] {
            queue.next_turn.push(Rc::new(message(id, id)));
            queue.enforce_memory_budget();
        }
        let report = queue.memory_report();
        assert_eq!(report.messages, 2);
        assert_eq!(report.dropped_messages, 1);
        assert_eq!(queue.next_turn[0].id, "b");
    }
}
