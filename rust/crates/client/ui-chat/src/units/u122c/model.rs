//! Chat view-node model and location/timeline facades for the snapshot builder.
//!
//! The TypeScript source reads these types from merge-extensible contracts
//! (`contract/chat-nodes.ts`, `contract/group-tree.ts`, `contract/snapshot.ts`)
//! and from `@deepseek-ai/dsh-client-ui-conversation`. The conversation engine
//! lane is still in flight, so this module pins the exact facts the builder
//! logic reads as a narrow local facade:
//!
//! - node payloads stay `serde_json::Value`, mirroring the established
//!   `ConversationViewNode { data: Value }` pattern of `ui-conversation`'s Rust
//!   port — the node-definition units own the typed payload shapes;
//! - [`ChatLocation`] carries exactly the boundary facts the oracle reads
//!   (`turn.start.seq/time`, `turn.end.seq/time`, `turn.status`, step
//!   coordinates, `end.data.reason.kind`);
//! - [`ChatTimelineSnapshot`] mirrors `ConversationTimelineSnapshot` plus the
//!   start/end times and seqs the legacy slice projects.
//!
//! Integration obligation: once the conversation-engine lane lands its own
//! location and timeline types, these facades should be replaced by
//! conversions from them without changing builder behavior.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::Value;

/// Chat group-tree positions from the outermost inward.
///
/// Exact port of `contract/group-tree.ts`; see that file for the position
/// semantics. Depth ordering decides [`is_at_or_outside`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChatGroupTree {
    Exchange,
    Input,
    Turn,
    Process,
}

impl ChatGroupTree {
    fn depth(self) -> u8 {
        match self {
            Self::Exchange => 0,
            Self::Input => 1,
            Self::Turn => 2,
            Self::Process => 3,
        }
    }
}

/// Test whether a Node stands at a group-tree position or outside it.
pub fn is_at_or_outside(group_tree: Option<ChatGroupTree>, position: ChatGroupTree) -> bool {
    match group_tree {
        Some(tree) => tree.depth() <= position.depth(),
        None => false,
    }
}

/// Row visibility; durable events and trajectory inspection remain intact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatVisibility {
    Visible,
    Hidden,
}

impl ChatVisibility {
    pub fn is_visible(self) -> bool {
        matches!(self, Self::Visible)
    }
}

/// Boundary status mirrored from the conversation engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChatLocationStatus {
    Open,
    Closed,
    #[default]
    Unknown,
}

impl ChatLocationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Unknown => "unknown",
        }
    }
}

/// The seq/time pair the builder reads from one boundary event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatBoundaryEvent {
    pub seq: f64,
    pub time: f64,
}

/// The facts the builder reads from a `turn/end` event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatTurnEnd {
    pub seq: f64,
    pub time: f64,
    /// `end.data.reason.kind` (`aborted` / `interrupted` / `error` / ...).
    pub reason_kind: Option<&'static str>,
}

/// Immutable resolved boundary for one Agent turn (facade of `TurnLocation`).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatTurnLocation {
    pub turn: u32,
    pub start: Option<ChatBoundaryEvent>,
    pub end: Option<ChatTurnEnd>,
    pub status: ChatLocationStatus,
}

/// Immutable resolved boundary for one Agent step (facade of `StepLocation`).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatStepLocation {
    pub turn: ChatTurnLocation,
    pub step: u32,
    pub status: ChatLocationStatus,
}

/// Engine-owned placement of one matched event in the Session hierarchy.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatLocation {
    Session,
    Turn(ChatTurnLocation),
    Step(ChatStepLocation),
    Unresolved,
}

impl ChatLocation {
    /// Read the Turn and Step a Location resolves to (`common.ts locationCoordinates`).
    pub fn coordinates(&self) -> (Option<u32>, Option<u32>) {
        match self {
            Self::Step(step) => (Some(step.turn.turn), Some(step.step)),
            Self::Turn(turn) => (Some(turn.turn), None),
            Self::Session | Self::Unresolved => (None, None),
        }
    }

    /// Owning turn boundary for turn/step locations.
    pub fn turn_boundary(&self) -> Option<&ChatTurnLocation> {
        match self {
            Self::Turn(turn) => Some(turn),
            Self::Step(step) => Some(&step.turn),
            Self::Session | Self::Unresolved => None,
        }
    }

    /// `locationTurnStatus`: the status of turn/step locations, else none.
    pub fn turn_status(&self) -> Option<ChatLocationStatus> {
        self.turn_boundary().map(|turn| turn.status)
    }
}

/// Identity string used for structural-change detection (`locationIdentity`).
pub fn location_identity(location: &ChatLocation) -> String {
    let (turn, step) = location.coordinates();
    let kind = match location {
        ChatLocation::Session => "session",
        ChatLocation::Turn(_) => "turn",
        ChatLocation::Step(_) => "step",
        ChatLocation::Unresolved => "unresolved",
    };
    format!(
        "{kind}:{}:{}",
        turn.map(|value| value.to_string()).unwrap_or_default(),
        step.map(|value| value.to_string()).unwrap_or_default()
    )
}

/// One Turn's facts inside the loaded timeline window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatTimelineTurn {
    pub start: Option<ChatBoundaryEvent>,
    pub end: Option<ChatTurnEnd>,
    pub status: ChatLocationStatus,
}

/// Loaded-Turn window the builder projects (facade of `ConversationTimelineSnapshot`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatTimelineSnapshot {
    pub turn_order: Vec<u32>,
    pub turns: BTreeMap<u32, ChatTimelineTurn>,
}

/// Final Chat render unit produced by a Chat business Definition.
///
/// Mirrors `ChatConversationViewNode` from `contract/chat-nodes.ts`; the payload
/// stays untyped because the merge-extensible `ChatNodeDataMap` members are
/// owned by the node-definition units.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatConversationViewNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    /// Sortable render position; fractional for synthetic rows.
    pub anchor_seq: f64,
    pub location: ChatLocation,
    pub visibility: ChatVisibility,
    pub group_tree: Option<ChatGroupTree>,
    pub data: Value,
}

impl ChatConversationViewNode {
    /// `contract/chat-visibility.ts isVisibleChatNode`.
    ///
    /// Excludes system prompts, permission commands, and normal Team toggle
    /// receipts; failed Team toggles remain visible.
    pub fn is_visible_chat_node(&self) -> bool {
        if self.kind == "command" {
            if data_str(&self.data, "name") == Some("permission") {
                return false;
            }
            if data_str(&self.data, "name") == Some("team") {
                let outcome_error = self
                    .data
                    .get("outcome")
                    .and_then(Value::as_object)
                    .and_then(|outcome| outcome.get("kind"))
                    .and_then(Value::as_str)
                    == Some("error");
                if !outcome_error {
                    let selection = data_str(&self.data, "args").map(str::trim);
                    if selection == Some("on") || selection == Some("off") {
                        return false;
                    }
                }
            }
        }
        self.visibility.is_visible() && self.kind != "system-prompt"
    }
}

/// Read a string field of a node payload.
pub fn data_str<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str)
}

/// Read a numeric field of a node payload.
pub fn data_f64(data: &Value, key: &str) -> Option<f64> {
    data.get(key).and_then(Value::as_f64)
}

/// Read distinct labels cited by a durable cross-session recall source.
///
/// Exact port of `sessionRecallLabels` (`event-projection.ts`): labels in
/// first-seen order, empty for every non-`session-reference` source.
pub fn session_recall_labels(source: &Value) -> Vec<String> {
    let Some(record) = source.as_object() else {
        return Vec::new();
    };
    if record.get("kind").and_then(Value::as_str) != Some("session-reference") {
        return Vec::new();
    }
    let Some(list) = record.get("references").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen: Vec<String> = Vec::new();
    for entry in list {
        let value = entry
            .as_object()
            .and_then(|item| item.get("label"))
            .and_then(Value::as_str)
            .filter(|label| !label.is_empty());
        if let Some(value) = value {
            if !seen.iter().any(|label| label == value) {
                seen.push(value.to_string());
            }
        }
    }
    seen
}

/// Read the skill name a durable skill-invocation injection loaded.
///
/// Exact port of `skillInvocationName` (`event-projection.ts`).
pub fn skill_invocation_name(source: &Value) -> Option<String> {
    let record = source.as_object()?;
    if record.get("kind").and_then(Value::as_str) != Some("skill-invocation") {
        return None;
    }
    record
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn recall_labels_first_seen_order() {
        let source = json!({
            "kind": "session-reference",
            "references": [{"label": "a"}, {"label": "b"}, {"label": "a"}, {"no": 1}],
        });
        assert_eq!(session_recall_labels(&source), vec!["a", "b"]);
        assert!(session_recall_labels(&json!({"kind": "other"})).is_empty());
        assert!(session_recall_labels(&Value::Null).is_empty());
    }

    #[test]
    fn skill_invocation_names() {
        assert_eq!(
            skill_invocation_name(&json!({"kind": "skill-invocation", "name": "x"})),
            Some("x".to_string())
        );
        assert_eq!(
            skill_invocation_name(&json!({"kind": "recall", "name": "x"})),
            None
        );
    }

    #[test]
    fn group_tree_depth() {
        assert!(is_at_or_outside(
            Some(ChatGroupTree::Exchange),
            ChatGroupTree::Input
        ));
        assert!(is_at_or_outside(
            Some(ChatGroupTree::Input),
            ChatGroupTree::Input
        ));
        assert!(!is_at_or_outside(
            Some(ChatGroupTree::Process),
            ChatGroupTree::Turn
        ));
        assert!(!is_at_or_outside(None, ChatGroupTree::Turn));
    }

    #[test]
    fn visibility_rules() {
        let mut node = ChatConversationViewNode {
            key: "k".into(),
            kind: "command".into(),
            id: "i".into(),
            anchor_seq: 1.0,
            location: ChatLocation::Unresolved,
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data: json!({"name": "permission"}),
        };
        assert!(!node.is_visible_chat_node());
        node.data = json!({"name": "team", "args": "on", "outcome": {"kind": "ok"}});
        assert!(!node.is_visible_chat_node());
        node.data = json!({"name": "team", "args": "on", "outcome": {"kind": "error"}});
        assert!(node.is_visible_chat_node());
        node.kind = "system-prompt".into();
        node.data = json!({});
        assert!(!node.is_visible_chat_node());
    }
}
