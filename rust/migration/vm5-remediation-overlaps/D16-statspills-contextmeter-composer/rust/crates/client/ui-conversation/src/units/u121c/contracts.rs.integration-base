//! Target-neutral contract vocabulary for conversation shell state.
//!
//! Session, token-meter, and interaction owner types are deliberately narrow
//! native facades: they carry the same fields and ordering as the TypeScript
//! contracts without depending on another migration lane's unfinished crate.

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub use crate::units::u117a::input_machine::{
    InputSubmitMode, MessageSubmission, MessageSubmissionState, RunMode, SubmissionModel,
    SubmissionSource,
};
pub use crate::units::u117a::request_inspection::SystemPromptNode;

/// Context usage rendered by conversation and chat status surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextOccupancy {
    pub percent: f64,
    pub used_tokens: f64,
    pub context_window: f64,
}

/// Latest token-meter pressure projection needed by the occupancy derivation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextPressureProjection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<f64>,
}

/// Resolve bounded display occupancy from independently updated pressure fields.
pub fn context_occupancy(pressure: Option<&ContextPressureProjection>) -> Option<ContextOccupancy> {
    let pressure = pressure?;
    let used_tokens = pressure.projected_tokens.or(pressure.pressure_tokens)?;
    let context_window = pressure.context_window?;
    Some(ContextOccupancy {
        percent: (used_tokens / context_window * 100.0).round().min(100.0),
        used_tokens,
        context_window,
    })
}

/// Why one session's composer is inert.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerBlock {
    /// Localized placeholder owned by the plugin that raised the block.
    pub reason: String,
}

/// Which model-facing role a logged non-user message plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextRole {
    Inject,
    Recall,
}

/// Role and producer name presented for one logged non-user message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextProducerView {
    pub role: ContextRole,
    pub label: Option<String>,
}

/// One durable context form this UI version knows how to present.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KnownContextForm {
    Instructions,
    Catalog,
    Snapshot,
    Notice,
    Relay,
    Recall,
}

/// Stable reader over target snapshots; owned concretely by the assembly lane.
pub trait ConversationViewSnapshotStore {
    fn get(&self, target: &str) -> Option<Value>;
    fn grouped(&self, target: &str) -> Option<Value>;
}

/// Latest registered target snapshots and their shell-level activity.
pub struct ConversationSnapshot<'a> {
    pub views: &'a dyn ConversationViewSnapshotStore,
    pub active_targets: BTreeSet<String>,
}

/// Session lifecycle facts needed by shell phase resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionLifecycleSnapshot {
    pub blank: bool,
    pub awaiting_first_turn: bool,
    pub running: bool,
    pub prompt_attempted: bool,
}

/// Shell phase derived from Session lifecycle and registered target activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationPhase {
    Blank,
    Engaging,
    Active,
}

/// Resolve the shell phase without adding Conversation data to the Session snapshot.
pub fn conversation_phase(
    session: &SessionLifecycleSnapshot,
    active_targets: usize,
) -> ConversationPhase {
    let active =
        active_targets > 0 || (!session.blank && !session.awaiting_first_turn) || session.running;
    if active {
        ConversationPhase::Active
    } else if session.prompt_attempted {
        ConversationPhase::Engaging
    } else {
        ConversationPhase::Blank
    }
}

/// Browser gesture offered to text interaction consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextInteractionTrigger {
    Selection,
    Contextmenu,
}

/// One conversation view tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTab {
    pub id: String,
    pub label: String,
}

/// One-shot focus request addressed to a Conversation View.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationViewRequest {
    pub view: String,
    pub focus: String,
}

/// Per-session state owned by the target-neutral Conversation shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationStoreState {
    pub draft: crate::units::u117a::draft_editor::DraftInput,
    pub view: Option<String>,
    pub view_request: Option<ConversationViewRequest>,
}

impl Default for ConversationStoreState {
    fn default() -> Self {
        Self {
            draft: crate::units::u117a::draft_editor::DraftInput::Text(String::new()),
            view: None,
            view_request: None,
        }
    }
}

/// Surface operation already normalized by the Session loader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SurfaceOp {
    Append {
        #[serde(rename = "op")]
        op: AppendTag,
    },
    Replace {
        op: ReplaceTag,
        start_seq: u64,
        end_seq: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "append")]
pub enum AppendTag {
    Append,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "replace")]
pub enum ReplaceTag {
    Replace,
}

impl SurfaceOp {
    pub fn append() -> Self {
        Self::Append {
            op: AppendTag::Append,
        }
    }

    pub fn replace(start_seq: u64, end_seq: u64) -> Self {
        Self::Replace {
            op: ReplaceTag::Replace,
            start_seq,
            end_seq,
        }
    }

    fn replacement(self) -> Option<(u64, u64)> {
        match self {
            Self::Append { .. } => None,
            Self::Replace {
                start_seq, end_seq, ..
            } => Some((start_seq, end_seq)),
        }
    }
}

/// Minimal durable event envelope consumed by system-prompt interpretation.
/// `data` remains open JSON so the session-format lane owns evolution.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEvent {
    pub seq: u64,
    pub time: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<SurfaceOp>,
}

/// Loaded system node and its surviving surface position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PositionedSystem {
    pub position: u64,
    pub node: SystemPromptNode,
}

/// Prompt facts at one log prefix; earlier instances remain valid for historical cards.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPromptState {
    pub first_seq: u64,
    pub uncertain: bool,
    pub nodes: Vec<PositionedSystem>,
    /// Replacement event seq → inherited surface position.
    pub replacements: BTreeMap<u64, u64>,
    pub effective: Option<SystemPromptNode>,
    pub introduced: Option<SystemPromptNode>,
}

fn extract_text_content(content: &Value, separator: &str, trim: bool) -> String {
    let mut texts: Vec<&str> = content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect();
    if trim {
        texts = texts
            .into_iter()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .collect();
    }
    texts.join(separator)
}

/// Apply a system event or positional replacement without retaining ordinary messages.
///
/// Replacement positions inherit their start endpoint rather than chronological
/// seq. Unknown older endpoint order makes the state uncertain and therefore
/// unavailable until prepend replay supplies the missing prefix.
pub fn inspect_system_prompt(
    previous: Option<&SystemPromptState>,
    event: &SessionEvent,
) -> SystemPromptState {
    let op = event.surface_op;
    let first_seq = previous.map_or(event.seq, |state| state.first_seq);
    let mut nodes = previous.map_or_else(Vec::new, |state| state.nodes.clone());
    let mut replacements = previous.map_or_else(BTreeMap::new, |state| state.replacements.clone());
    let unknown_endpoint = |seq: u64| seq < first_seq && !replacements.contains_key(&seq);
    let uncertain = previous.is_some_and(|state| state.uncertain)
        || op
            .and_then(SurfaceOp::replacement)
            .is_some_and(|(start, end)| unknown_endpoint(start) || unknown_endpoint(end));
    if uncertain {
        return SystemPromptState {
            first_seq,
            uncertain,
            nodes: Vec::new(),
            replacements: BTreeMap::new(),
            effective: None,
            introduced: None,
        };
    }

    let mut position = event.seq;
    if let Some((start, end)) = op.and_then(SurfaceOp::replacement) {
        position = replacements.get(&start).copied().unwrap_or(start);
        let end_position = replacements.get(&end).copied().unwrap_or(end);
        nodes.retain(|item| item.position < position || item.position > end_position);
        replacements.retain(|_, value| *value < position || *value > end_position);
        replacements.insert(event.seq, position);
    }

    let mut introduced = None;
    if event.kind == "system/message" {
        let content = event
            .data
            .get("message")
            .and_then(|message| message.get("content"))
            .cloned()
            .unwrap_or(Value::Null);
        introduced = Some(SystemPromptNode {
            seq: event.seq,
            time: event.time,
            turn: event.data.get("turn").and_then(Value::as_u64).unwrap_or(0) as u32,
            step: event.data.get("step").and_then(Value::as_u64).unwrap_or(0) as u32,
            text: extract_text_content(&content, "\n\n", true),
            update: matches!(op, Some(SurfaceOp::Append { .. }))
                && previous
                    .is_some_and(|state| state.nodes.iter().any(|item| !item.node.text.is_empty())),
        });
    }
    if let Some(node) = introduced.clone() {
        nodes.push(PositionedSystem { position, node });
        nodes.sort_by_key(|item| item.position);
    }

    let non_empty: Vec<&PositionedSystem> = nodes
        .iter()
        .filter(|item| !item.node.text.is_empty())
        .collect();
    let surviving = non_empty.last().map(|item| &item.node);
    let text = non_empty
        .iter()
        .map(|item| item.node.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut effective = previous.and_then(|state| state.effective.clone());
    if effective.as_ref().is_some_and(|node| node.text != text)
        || (effective.is_none() && !text.is_empty())
    {
        effective = Some(SystemPromptNode {
            seq: event.seq,
            time: event.time,
            turn: surviving.map_or(0, |node| node.turn),
            step: surviving.map_or(0, |node| node.step),
            text,
            update: introduced.as_ref().is_some_and(|node| node.update),
        });
    }
    SystemPromptState {
        first_seq,
        uncertain,
        nodes,
        replacements,
        effective,
        introduced,
    }
}

/// Construct a normalized system message event in tests and session adapters.
pub fn system_message_event(
    seq: u64,
    text: &str,
    replacement: Option<u64>,
    turn: u32,
    step: u32,
) -> SessionEvent {
    SessionEvent {
        seq,
        time: seq,
        kind: "system/message".into(),
        data: dsh_prelude::serde_json::json!({
            "turn": turn,
            "step": step,
            "message": {"role":"system","content":[{"type":"text","text":text}]}
        }),
        surface_op: Some(match replacement {
            Some(start) => SurfaceOp::replace(start, start),
            None => SurfaceOp::append(),
        }),
    }
}

/// Construct a positional replacement event with no message payload.
pub fn replacement_event(seq: u64, start: u64, end: u64) -> SessionEvent {
    SessionEvent {
        seq,
        time: seq,
        kind: "user/message".into(),
        data: dsh_prelude::serde_json::json!({"role":"user","content":[]}),
        surface_op: Some(SurfaceOp::replace(start, end)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(seq: u64, text: &str) -> SessionEvent {
        system_message_event(seq, text, None, 1, seq as u32)
    }

    fn replace_system(seq: u64, text: &str, replaces: u64) -> SessionEvent {
        system_message_event(seq, text, Some(replaces), 1, seq as u32)
    }

    fn fold(events: &[SessionEvent]) -> SystemPromptState {
        let mut state = None;
        for event in events {
            state = Some(inspect_system_prompt(state.as_ref(), event));
        }
        state.expect("at least one event")
    }

    #[test]
    fn occupancy_prefers_projected_and_caps_percent() {
        let pressure = ContextPressureProjection {
            projected_tokens: Some(150.0),
            pressure_tokens: Some(100.0),
            context_window: Some(100.0),
        };
        assert_eq!(context_occupancy(Some(&pressure)).unwrap().percent, 100.0);
        assert!(context_occupancy(None).is_none());
    }

    #[test]
    fn phase_matches_shell_precedence() {
        let blank = SessionLifecycleSnapshot {
            blank: true,
            awaiting_first_turn: true,
            running: false,
            prompt_attempted: false,
        };
        assert_eq!(conversation_phase(&blank, 0), ConversationPhase::Blank);
        assert_eq!(
            conversation_phase(
                &SessionLifecycleSnapshot {
                    prompt_attempted: true,
                    ..blank
                },
                0
            ),
            ConversationPhase::Engaging
        );
        assert_eq!(conversation_phase(&blank, 1), ConversationPhase::Active);
        assert_eq!(
            conversation_phase(
                &SessionLifecycleSnapshot {
                    running: true,
                    ..blank
                },
                0
            ),
            ConversationPhase::Active
        );
    }

    #[test]
    fn system_prompt_tracks_head_replacements_and_later_updates() {
        let events = vec![
            system(1, "initial"),
            system(3, "updated"),
            system(5, "tail"),
        ];
        let mut all = events.clone();
        all.push(replace_system(8, "snapshot", 1));
        all.push(replacement_event(9, 2, 4));
        let first = fold(&all);
        assert_eq!(
            first
                .nodes
                .iter()
                .map(|item| item.node.text.as_str())
                .collect::<Vec<_>>(),
            ["snapshot", "tail"]
        );
        let mut repeated = all;
        repeated.push(replace_system(10, "new snapshot", 8));
        repeated.push(replacement_event(11, 9, 5));
        let repeated = fold(&repeated);
        assert_eq!(
            repeated
                .nodes
                .iter()
                .map(|item| item.node.text.as_str())
                .collect::<Vec<_>>(),
            ["new snapshot"]
        );
    }

    #[test]
    fn unknown_replacement_order_withholds_prompt() {
        let tail = [replace_system(6, "C", 3), replace_system(7, "D", 5)];
        assert!(fold(&tail).effective.is_none());
        let prefix = [system(1, "A"), system(3, "B"), replace_system(5, "A2", 1)];
        let all = prefix.into_iter().chain(tail).collect::<Vec<_>>();
        assert_eq!(fold(&all).effective.unwrap().text, "D\n\nC");
    }

    #[test]
    fn replacement_can_restore_shadowed_prompt_without_identity_rebuild() {
        let a = fold(&[system(1, "A")]);
        let b = inspect_system_prompt(Some(&a), &system(4, "B"));
        let restored = inspect_system_prompt(Some(&b), &replacement_event(7, 3, 5));
        assert_eq!(restored.effective.as_ref().unwrap().text, "A");
        assert_eq!(restored.effective.as_ref().unwrap().seq, 7);
        assert!(!restored.effective.as_ref().unwrap().update);
        let same = inspect_system_prompt(Some(&restored), &replacement_event(8, 7, 7));
        assert_eq!(same.effective, restored.effective);
    }

    #[test]
    fn empty_system_text_is_not_a_prompt_and_blocks_join_exactly() {
        assert!(
            inspect_system_prompt(None, &system(2, ""))
                .effective
                .is_none()
        );
        let mut event = system(1, "ignored");
        event.data["message"]["content"] = dsh_prelude::serde_json::json!([
            {"type":"text","text":" A "},
            {"type":"reasoning","text":"ignored"},
            {"type":"text","text":"B"}
        ]);
        assert_eq!(
            inspect_system_prompt(None, &event).effective.unwrap().text,
            "A\n\nB"
        );
    }

    #[test]
    fn replacement_endpoints_shadowed_inside_range_are_dropped() {
        let first = fold(&[system(1, "A"), replace_system(2, "B", 1)]);
        let mut state = first.clone();
        for seq in 3..100 {
            state = inspect_system_prompt(Some(&state), &replace_system(seq, "C", seq - 1));
        }
        assert_eq!(state.replacements.len(), 1);
        assert_eq!(state.replacements.get(&99), Some(&1));
        assert_eq!(first.replacements.get(&2), Some(&1));
    }
}
