//! Ordered Chat-flow row planning from `ChatFlow.tsx`.
//!
//! Rendering stays outside this platform-neutral module, but the ordering and
//! identity decisions are the externally visible behavior: process/group rows
//! keep their projected positions, transcript echoes lead or open a Turn in
//! claim order, the running status keeps one stable slot, and steering echoes
//! follow it.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PendingSubmissionPlacement {
    Transcript,
    Queued,
    Steering,
}

/// Local prompt-submission echo accepted by the Host but not yet durable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSubmission {
    pub request_id: String,
    pub placement: PendingSubmissionPlacement,
    pub time: u64,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Value>,
}

/// Host-pending steering item without a local submission echo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingSteering {
    pub id: String,
    pub content: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PendingInput {
    Submission(PendingSubmission),
    Steering(PendingSteering),
}

/// Whether the echo is a local submission rather than a Host-pending steering item.
pub fn is_local_submission(item: &PendingInput) -> bool {
    matches!(item, PendingInput::Submission(_))
}

/// Whether the echo is a local submission that opens a new Turn.
pub fn is_transcript_echo(item: &PendingInput) -> bool {
    matches!(
        item,
        PendingInput::Submission(PendingSubmission {
            placement: PendingSubmissionPlacement::Transcript,
            ..
        })
    )
}

impl PendingInput {
    pub fn key(&self) -> &str {
        match self {
            Self::Submission(submission) => &submission.request_id,
            Self::Steering(steering) => &steering.id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatEntryKind {
    Node,
    Group,
}

/// One already-projected Chat render entry, identified by its stable key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatFlowEntry {
    pub kind: ChatEntryKind,
    pub key: String,
    pub group_part: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatFlowRowKey {
    Node(String),
    Group(String),
    Pending(String),
    RunningStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingInputPartition {
    pub leading: Vec<String>,
    pub opening: Vec<String>,
    pub pending: Vec<String>,
}

/// Partition pending echoes exactly like the React flow. `firstTranscript` is
/// `-1` when absent, so no item can satisfy `index <= firstTranscript`.
pub fn partition_pending_inputs(items: &[PendingInput]) -> PendingInputPartition {
    let first_transcript = items.iter().position(is_transcript_echo);
    let mut partition = PendingInputPartition::default();
    for (index, item) in items.iter().enumerate() {
        if first_transcript.is_some_and(|first| index <= first) {
            partition.leading.push(item.key().to_owned());
        } else if is_transcript_echo(item) {
            partition.opening.push(item.key().to_owned());
        } else {
            partition.pending.push(item.key().to_owned());
        }
    }
    partition
}

/// Tail facts needed for the empty-turn-process insertion rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenTurnProcessTail {
    pub turn: u32,
}

/// Build the complete keyed row order. `tail_open_process` is present only
/// when the final entry is a `turn-process` node attached to an open Turn.
pub fn plan_chat_flow_rows(
    entries: &[ChatFlowEntry],
    pending_inputs: &[PendingInput],
    running_or_holding: bool,
    last_input_turn: Option<u32>,
    tail_open_process: Option<OpenTurnProcessTail>,
) -> Vec<ChatFlowRowKey> {
    let mut rows: Vec<ChatFlowRowKey> = entries
        .iter()
        .map(|entry| match entry.kind {
            ChatEntryKind::Node => ChatFlowRowKey::Node(entry.key.clone()),
            ChatEntryKind::Group => ChatFlowRowKey::Group(entry.key.clone()),
        })
        .collect();
    let partition = partition_pending_inputs(pending_inputs);
    let mut leading = partition.leading;
    if let Some(tail) = tail_open_process {
        if last_input_turn != Some(tail.turn) && !rows.is_empty() {
            let insert_at = rows.len() - 1;
            for (offset, key) in leading.drain(..).enumerate() {
                rows.insert(insert_at + offset, ChatFlowRowKey::Pending(key));
            }
        }
    }
    rows.extend(leading.into_iter().map(ChatFlowRowKey::Pending));
    rows.extend(partition.opening.into_iter().map(ChatFlowRowKey::Pending));
    if running_or_holding {
        rows.push(ChatFlowRowKey::RunningStatus);
    }
    rows.extend(partition.pending.into_iter().map(ChatFlowRowKey::Pending));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submission(id: &str, placement: PendingSubmissionPlacement) -> PendingInput {
        PendingInput::Submission(PendingSubmission {
            request_id: id.into(),
            placement,
            time: 0,
            text: id.into(),
            attachments: Vec::new(),
        })
    }

    fn steering(id: &str) -> PendingInput {
        PendingInput::Steering(PendingSteering {
            id: id.into(),
            content: Vec::new(),
        })
    }

    #[test]
    fn local_transcript_echoes_lead_and_open_in_claim_order() {
        let items = vec![
            steering("s-before"),
            submission("first", PendingSubmissionPlacement::Transcript),
            steering("between"),
            submission("second", PendingSubmissionPlacement::Transcript),
            steering("after"),
        ];
        let partition = partition_pending_inputs(&items);
        assert_eq!(partition.leading, vec!["s-before", "first"]);
        assert_eq!(partition.opening, vec!["second"]);
        assert_eq!(partition.pending, vec!["between", "after"]);
    }

    #[test]
    fn empty_open_process_receives_leading_echoes_before_tail() {
        let entries = vec![
            ChatFlowEntry {
                kind: ChatEntryKind::Node,
                key: "prompt".into(),
                group_part: None,
            },
            ChatFlowEntry {
                kind: ChatEntryKind::Node,
                key: "process".into(),
                group_part: None,
            },
        ];
        let items = vec![
            steering("lead"),
            submission("echo", PendingSubmissionPlacement::Transcript),
        ];
        let rows = plan_chat_flow_rows(
            &entries,
            &items,
            true,
            Some(2),
            Some(OpenTurnProcessTail { turn: 1 }),
        );
        assert_eq!(
            rows,
            vec![
                ChatFlowRowKey::Node("prompt".into()),
                ChatFlowRowKey::Pending("lead".into()),
                ChatFlowRowKey::Pending("echo".into()),
                ChatFlowRowKey::Node("process".into()),
                ChatFlowRowKey::RunningStatus,
            ]
        );
    }

    #[test]
    fn nontranscript_echoes_follow_the_stable_running_slot() {
        let rows = plan_chat_flow_rows(&[], &[steering("steer")], true, None, None);
        assert_eq!(
            rows,
            vec![
                ChatFlowRowKey::RunningStatus,
                ChatFlowRowKey::Pending("steer".into())
            ]
        );
    }
}
