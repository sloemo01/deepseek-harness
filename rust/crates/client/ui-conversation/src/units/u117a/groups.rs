//! Definition-owned grouping contracts over materialized conversation nodes.

use std::collections::BTreeMap;
use std::fmt;

use dsh_prelude::serde::{Deserialize, Serialize};

macro_rules! branded_string {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({:?})"), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

branded_string!(
    NodeKey,
    "Existing node identity, without allocating another execution node."
);
branded_string!(
    GroupKey,
    "Definition-local group identity within one session and target."
);

/// Target-neutral immutable business node consumed by grouping.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConversationViewNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub data: dsh_prelude::serde_json::Value,
}

/// Reference-stable turn/step facts published beside view nodes.
///
/// The full engine owns rich turn locations. Grouping needs only ordering and
/// membership, so this narrow facade carries the same topology without
/// exposing mutable engine internals.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConversationTimelineSnapshot {
    pub turn_order: Vec<u32>,
    pub turns: BTreeMap<u32, TurnLocationSummary>,
}

/// Narrow immutable turn topology visible to grouping definitions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnLocationSummary {
    pub turn: u32,
    pub steps: Vec<u32>,
    pub status: LocationStatus,
}

/// Boundary status mirrored from the conversation engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocationStatus {
    Open,
    Closed,
    #[default]
    Unknown,
}

/// One whole node or a renderer-owned part of that node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeReference {
    pub key: NodeKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_part: Option<String>,
}

/// Root-list reference to a separately observed group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReference {
    pub key: GroupKey,
}

/// The two supported root rendering positions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RenderEntry {
    Node {
        key: NodeKey,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group_part: Option<String>,
    },
    Group {
        key: GroupKey,
    },
}

impl RenderEntry {
    pub fn node(key: impl Into<NodeKey>, group_part: Option<String>) -> Self {
        Self::Node {
            key: key.into(),
            group_part,
        }
    }

    pub fn group(key: impl Into<GroupKey>) -> Self {
        Self::Group { key: key.into() }
    }

    pub fn node_reference(&self) -> Option<NodeReference> {
        match self {
            Self::Node { key, group_part } => Some(NodeReference {
                key: key.clone(),
                group_part: group_part.clone(),
            }),
            Self::Group { .. } => None,
        }
    }
}

/// Immutable group data and its ordered, non-nested node references.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupSnapshot<Data> {
    pub key: GroupKey,
    pub data: Data,
    pub members: Vec<NodeReference>,
}

/// Complete or incremental grouping operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupUpdate<Data> {
    /// Complete root sequence; omitted in an apply update to preserve it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<RenderEntry>>,
    pub groups: GroupOperation<Data>,
}

/// Group operation for one atomic grouping update.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GroupOperation<Data> {
    Replace {
        snapshots: Vec<GroupSnapshot<Data>>,
    },
    Apply {
        upserts: Vec<GroupSnapshot<Data>>,
        removes: Vec<GroupKey>,
    },
}

/// Target-processed node values before and after one update.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeChange<Node> {
    pub previous: Option<Node>,
    pub current: Node,
}

/// Owning turn and immediate neighbours in visible target order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupNodePosition {
    pub turn: Option<u32>,
    pub previous: Option<NodeKey>,
    pub next: Option<NodeKey>,
}

/// Target-local grouping input. Reader callbacks are synchronous and valid
/// only while a definition update is being evaluated, as in the TypeScript contract.
pub enum ConversationGroupInput<'a, Node> {
    Replace {
        order: &'a [NodeKey],
        read_node: &'a dyn Fn(&NodeKey) -> Option<Node>,
        read_turn: &'a dyn Fn(u32) -> Vec<NodeKey>,
        read_position: &'a dyn Fn(&NodeKey) -> Option<GroupNodePosition>,
        timeline: &'a ConversationTimelineSnapshot,
    },
    Apply {
        order: &'a [NodeKey],
        read_node: &'a dyn Fn(&NodeKey) -> Option<Node>,
        read_turn: &'a dyn Fn(u32) -> Vec<NodeKey>,
        read_position: &'a dyn Fn(&NodeKey) -> Option<GroupNodePosition>,
        timeline: &'a ConversationTimelineSnapshot,
        changes: &'a [NodeChange<Node>],
        changed_turns: &'a [u32],
        changed_turn_orders: &'a [u32],
    },
}

impl<'a, Node> ConversationGroupInput<'a, Node> {
    pub fn order(&self) -> &'a [NodeKey] {
        match self {
            Self::Replace { order, .. } | Self::Apply { order, .. } => order,
        }
    }

    pub fn timeline(&self) -> &'a ConversationTimelineSnapshot {
        match self {
            Self::Replace { timeline, .. } | Self::Apply { timeline, .. } => timeline,
        }
    }

    pub fn read_node(&self, key: &NodeKey) -> Option<Node> {
        match self {
            Self::Replace { read_node, .. } | Self::Apply { read_node, .. } => read_node(key),
        }
    }

    pub fn read_turn(&self, turn: u32) -> Vec<NodeKey> {
        match self {
            Self::Replace { read_turn, .. } | Self::Apply { read_turn, .. } => read_turn(turn),
        }
    }

    pub fn read_position(&self, key: &NodeKey) -> Option<GroupNodePosition> {
        match self {
            Self::Replace { read_position, .. } | Self::Apply { read_position, .. } => {
                read_position(key)
            }
        }
    }
}

/// Framework-owned state for one session's registered group definition.
pub struct ConversationGroupContext<'a, State> {
    pub state: &'a State,
}

/// Business grouping rules, driven after the target builder has installed nodes.
pub trait ConversationGroupDefinition<Node, State, Data> {
    fn kind(&self) -> &str;
    fn target(&self) -> &str;
    fn create(&self) -> State;
    fn update(&self, state: State, input: ConversationGroupInput<'_, Node>) -> State;
    fn build_groups(&self, state: &State) -> Option<GroupUpdate<Data>>;
}
