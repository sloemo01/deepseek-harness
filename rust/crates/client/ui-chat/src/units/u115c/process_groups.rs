//! Chat-owned segmentation and incremental summaries over materialized Node
//! inputs (`conversation-nodes/process-groups.ts`).

use std::collections::{HashMap, HashSet};

use dsh_client_ui_conversation::units::u117a::groups::{
    ConversationGroupDefinition, ConversationGroupInput, GroupKey, GroupNodePosition,
    GroupOperation, GroupSnapshot, GroupUpdate, LocationStatus, NodeChange, NodeKey, NodeReference,
    RenderEntry,
};

use crate::units::u115a::model::{
    ChatGroupTree, ChatNode, ProcessActivitySummary, ProcessGroupData, has_assistant_reply_content,
    is_at_or_outside, is_visible_chat_node,
};
use crate::units::u115a::projection::process_activity;

pub type ProcessInput<'a> = ConversationGroupInput<'a, ChatNode>;

fn turn_of(node: &ChatNode) -> Option<u32> {
    node.location.coordinates().0
}

fn reasoning(node: &ChatNode) -> bool {
    node.kind() == "assistant-step"
        && matches!(&node.data, crate::units::u115a::model::ChatNodeData::AssistantStep(data) if data.blocks.iter().any(|block| matches!(block, crate::units::u115a::model::AssistantBlock::Reasoning { text } if !text.trim().is_empty())))
}

fn reply(node: &ChatNode) -> bool {
    node.kind() == "assistant-step"
        && matches!(&node.data, crate::units::u115a::model::ChatNodeData::AssistantStep(data) if has_assistant_reply_content(&data.blocks))
}

fn same_summary(left: &ProcessActivitySummary, right: &ProcessActivitySummary) -> bool {
    left == right
}

fn same_members(left: &[NodeReference], right: &[NodeReference]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.key == right.key && left.group_part == right.group_part)
}

fn structure_changed(previous: Option<&ChatNode>, current: &ChatNode) -> bool {
    if !is_visible_chat_node(current)
        && previous.is_none_or(|previous| !is_visible_chat_node(previous))
    {
        return false;
    }
    let Some(previous) = previous else {
        return true;
    };
    previous.kind() != current.kind()
        || turn_of(previous) != turn_of(current)
        || is_visible_chat_node(previous) != is_visible_chat_node(current)
        || previous.group_tree != current.group_tree
        || reasoning(previous) != reasoning(current)
        || reply(previous) != reply(current)
}

fn read_node(input: &ProcessInput<'_>, key: &NodeKey) -> ChatNode {
    input
        .read_node(key)
        .unwrap_or_else(|| panic!("Chat grouping input is missing Node {key}"))
}

fn read_position(input: &ProcessInput<'_>, key: &NodeKey) -> GroupNodePosition {
    input
        .read_position(key)
        .unwrap_or_else(|| panic!("Chat grouping order is missing position for Node {key}"))
}

fn node_key(key: &str) -> NodeKey {
    NodeKey::new(key)
}

fn push_unique<T: PartialEq>(values: &mut Vec<T>, value: T) {
    if !values.contains(&value) {
        values.push(value);
    }
}

fn touch_changed<'a>(
    changed: &'a mut HashMap<u32, Vec<NodeKey>>,
    changed_order: &mut Vec<u32>,
    turn: u32,
) -> &'a mut Vec<NodeKey> {
    if !changed.contains_key(&turn) {
        changed_order.push(turn);
        changed.insert(turn, Vec::new());
    }
    changed.get_mut(&turn).expect("touched turn exists")
}

/// One group's members and cached summary, refreshed together when content changes.
#[derive(Clone)]
struct ProcessGroup {
    key: GroupKey,
    turn: u32,
    members: Vec<NodeReference>,
    nodes: Vec<ChatNode>,
    snapshot: GroupSnapshot<ProcessGroupData>,
}

impl ProcessGroup {
    fn new(key: GroupKey, turn: u32, members: Vec<NodeReference>) -> Self {
        Self {
            snapshot: GroupSnapshot {
                key: key.clone(),
                data: ProcessGroupData {
                    turn,
                    closed: false,
                    summary: ProcessActivitySummary::default(),
                },
                members: members.clone(),
            },
            key,
            turn,
            members,
            nodes: Vec::new(),
        }
    }

    fn refresh(&mut self, input: &ProcessInput<'_>, closed: bool) {
        let nodes: Vec<ChatNode> = self
            .members
            .iter()
            .map(|member| read_node(input, &member.key))
            .collect();
        let unchanged = nodes.len() == self.nodes.len()
            && nodes
                .iter()
                .zip(&self.nodes)
                .all(|(node, previous)| node == previous);
        let previous = self.snapshot.data.clone();
        let activity = if unchanged && previous.closed == closed {
            previous.summary.clone()
        } else {
            let refs: Vec<&ChatNode> = nodes.iter().collect();
            process_activity(&refs)
        };
        let summary = if closed {
            ProcessActivitySummary {
                counts: activity.counts,
                running: None,
                running_detail: String::new(),
                preparing: false,
            }
        } else {
            activity
        };
        self.nodes = nodes;
        if previous.closed != closed || !same_summary(&previous.summary, &summary) {
            self.snapshot = GroupSnapshot {
                key: self.key.clone(),
                members: self.members.clone(),
                data: ProcessGroupData {
                    turn: self.turn,
                    closed,
                    summary,
                },
            };
        }
    }
}

/// One Turn's grouping result and member lookup; summaries stay with their groups.
struct TurnGroups {
    turn: u32,
    groups: HashMap<GroupKey, ProcessGroup>,
    group_order: Vec<GroupKey>,
    membership: HashMap<NodeKey, GroupKey>,
    roots: HashMap<NodeKey, Vec<RenderEntry>>,
}

impl TurnGroups {
    fn new(turn: u32) -> Self {
        Self {
            turn,
            groups: HashMap::new(),
            group_order: Vec::new(),
            membership: HashMap::new(),
            roots: HashMap::new(),
        }
    }

    fn references(&self, key: &NodeKey) -> &[RenderEntry] {
        self.roots.get(key).map_or(&[], Vec::as_slice)
    }

    fn snapshots(&self) -> Vec<GroupSnapshot<ProcessGroupData>> {
        self.group_order
            .iter()
            .filter_map(|key| self.groups.get(key))
            .map(|group| group.snapshot.clone())
            .collect()
    }

    fn refresh(
        &mut self,
        input: &ProcessInput<'_>,
        changed: &[NodeKey],
    ) -> Vec<GroupSnapshot<ProcessGroupData>> {
        let mut dirty = Vec::<GroupKey>::new();
        for node in changed {
            if let Some(group) = self.membership.get(node) {
                push_unique(&mut dirty, group.clone());
            }
        }
        let ended = input
            .timeline()
            .turns
            .get(&self.turn)
            .is_some_and(|turn| turn.status == LocationStatus::Closed);
        if ended {
            for group in self.groups.values() {
                if !group.snapshot.data.closed {
                    push_unique(&mut dirty, group.key.clone());
                }
            }
        }
        let mut upserts = Vec::new();
        for key in dirty {
            let Some(group) = self.groups.get_mut(&key) else {
                continue;
            };
            let previous = group.snapshot.clone();
            let closed = previous.data.closed || ended;
            group.refresh(input, closed);
            if group.snapshot != previous {
                upserts.push(group.snapshot.clone());
            }
        }
        upserts
    }

    #[allow(clippy::too_many_arguments)]
    fn flush_pending(
        &self,
        pending: &mut Vec<NodeReference>,
        closed: bool,
        input: &ProcessInput<'_>,
        added: &HashSet<NodeKey>,
        groups: &mut HashMap<GroupKey, ProcessGroup>,
        group_order: &mut Vec<GroupKey>,
        membership: &mut HashMap<NodeKey, GroupKey>,
        roots: &mut HashMap<NodeKey, Vec<RenderEntry>>,
        upserts: &mut Vec<GroupSnapshot<ProcessGroupData>>,
    ) {
        let Some(first) = pending.first().cloned() else {
            return;
        };
        let retained = self.extended_group(pending, added);
        let key = retained.as_ref().map_or_else(
            || {
                GroupKey::new(
                    dsh_prelude::serde_json::json!([
                        "process",
                        first.key.0.clone(),
                        first.group_part.clone(),
                    ])
                    .to_string(),
                )
            },
            |group| group.key.clone(),
        );
        let previous = self.groups.get(&key).cloned();
        let before = previous.as_ref().map(|group| group.snapshot.clone());
        let mut group = match previous {
            Some(previous) if same_members(&previous.members, pending) => previous,
            _ => ProcessGroup::new(key.clone(), self.turn, pending.clone()),
        };
        let ended = input
            .timeline()
            .turns
            .get(&self.turn)
            .is_some_and(|turn| turn.status == LocationStatus::Closed);
        group.refresh(input, closed || ended);
        if !groups.contains_key(&group.key) {
            group_order.push(group.key.clone());
        }
        groups.insert(group.key.clone(), group.clone());
        roots
            .entry(first.key.clone())
            .or_default()
            .push(RenderEntry::Group {
                key: group.key.clone(),
            });
        for member in pending.iter() {
            membership.insert(member.key.clone(), group.key.clone());
        }
        if before.as_ref() != Some(&group.snapshot) {
            upserts.push(group.snapshot.clone());
        }
        pending.clear();
    }

    fn rebuild(
        &mut self,
        input: &ProcessInput<'_>,
        added: &HashSet<NodeKey>,
    ) -> (Vec<GroupSnapshot<ProcessGroupData>>, Vec<GroupKey>) {
        let mut roots = HashMap::<NodeKey, Vec<RenderEntry>>::new();
        let mut groups = HashMap::<GroupKey, ProcessGroup>::new();
        let mut group_order = Vec::<GroupKey>::new();
        let mut membership = HashMap::<NodeKey, GroupKey>::new();
        let mut pending = Vec::<NodeReference>::new();
        let mut upserts = Vec::new();
        let mut previous_key: Option<NodeKey> = None;
        let mut followed = false;

        for key in input.read_turn(self.turn) {
            let position = read_position(input, &key);
            if previous_key
                .as_ref()
                .is_some_and(|previous| position.previous.as_ref() != Some(previous))
            {
                self.flush_pending(
                    &mut pending,
                    true,
                    input,
                    added,
                    &mut groups,
                    &mut group_order,
                    &mut membership,
                    &mut roots,
                    &mut upserts,
                );
            }
            previous_key = Some(key.clone());
            followed = position.next.is_some();
            let node = read_node(input, &key);
            if is_at_or_outside(node.group_tree, ChatGroupTree::Process) {
                self.flush_pending(
                    &mut pending,
                    true,
                    input,
                    added,
                    &mut groups,
                    &mut group_order,
                    &mut membership,
                    &mut roots,
                    &mut upserts,
                );
                roots
                    .entry(key.clone())
                    .or_default()
                    .push(RenderEntry::Node {
                        key,
                        group_part: None,
                    });
            } else if node.kind() == "assistant-step" {
                // One Node, two rows: reasoning joins the step run, a reply stands outside it.
                if reasoning(&node) {
                    pending.push(NodeReference {
                        key: key.clone(),
                        group_part: Some("reasoning".to_owned()),
                    });
                }
                if reply(&node) {
                    self.flush_pending(
                        &mut pending,
                        true,
                        input,
                        added,
                        &mut groups,
                        &mut group_order,
                        &mut membership,
                        &mut roots,
                        &mut upserts,
                    );
                    roots
                        .entry(key.clone())
                        .or_default()
                        .push(RenderEntry::Node {
                            key,
                            group_part: Some("response".to_owned()),
                        });
                }
            } else {
                pending.push(NodeReference {
                    key,
                    group_part: None,
                });
            }
        }
        self.flush_pending(
            &mut pending,
            followed,
            input,
            added,
            &mut groups,
            &mut group_order,
            &mut membership,
            &mut roots,
            &mut upserts,
        );
        let removes: Vec<GroupKey> = self
            .group_order
            .iter()
            .filter(|key| !groups.contains_key(*key))
            .cloned()
            .collect();
        self.groups = groups;
        self.group_order = group_order;
        self.membership = membership;
        self.roots = roots;
        (upserts, removes)
    }

    fn extended_group(
        &self,
        members: &[NodeReference],
        added: &HashSet<NodeKey>,
    ) -> Option<ProcessGroup> {
        // Reuse identity only while the complete old group remains between newly visible members.
        let offset = members
            .iter()
            .position(|member| !added.contains(&member.key))?;
        let first = members.get(offset)?;
        let key = self.membership.get(&first.key)?;
        let previous = self.groups.get(key)?;
        if offset + previous.members.len() > members.len() {
            return None;
        }
        for index in 0..previous.members.len() {
            let before = previous.members.get(index)?;
            let after = members.get(offset + index)?;
            if before.key != after.key || before.group_part != after.group_part {
                return None;
            }
        }
        for member in &members[offset + previous.members.len()..] {
            if !added.contains(&member.key) {
                return None;
            }
        }
        let mut retained = previous.clone();
        retained.members = members.to_vec();
        Some(retained)
    }
}

/// Session-local Turn results; ordinary updates never read other Turns' Node contents.
#[derive(Default)]
pub struct ProcessState {
    turns: HashMap<u32, TurnGroups>,
    turn_order: Vec<u32>,
    order: Vec<NodeKey>,
    pending: Option<GroupUpdate<ProcessGroupData>>,
}

impl ProcessState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Consume one synchronous Builder input without retaining its readers.
    pub fn accept(&mut self, input: ProcessInput<'_>) {
        if matches!(input, ConversationGroupInput::Replace { .. }) {
            let previous_keys: HashSet<NodeKey> = self.order.iter().cloned().collect();
            let added: HashSet<NodeKey> = input
                .order()
                .iter()
                .filter(|key| !previous_keys.contains(*key))
                .cloned()
                .collect();
            let mut turns = HashMap::<u32, TurnGroups>::new();
            let mut turn_order = Vec::<u32>::new();
            for key in input.order() {
                let Some(turn) = read_position(&input, key).turn else {
                    continue;
                };
                if turns.contains_key(&turn) {
                    continue;
                }
                let mut groups = self
                    .turns
                    .remove(&turn)
                    .unwrap_or_else(|| TurnGroups::new(turn));
                groups.rebuild(&input, &added);
                turns.insert(turn, groups);
                push_unique(&mut turn_order, turn);
            }
            self.turns = turns;
            self.turn_order = turn_order;
            self.order = input.order().to_vec();
            self.pending = Some(GroupUpdate {
                entries: Some(self.root_entries(&input)),
                groups: GroupOperation::Replace {
                    snapshots: self
                        .turn_order
                        .iter()
                        .filter_map(|turn| self.turns.get(turn))
                        .flat_map(|turn| turn.snapshots())
                        .collect(),
                },
            });
            return;
        }

        let (changes, changed_turns, changed_turn_orders) = match &input {
            ConversationGroupInput::Apply {
                changes,
                changed_turns,
                changed_turn_orders,
                ..
            } => (*changes, *changed_turns, *changed_turn_orders),
            ConversationGroupInput::Replace { .. } => unreachable!(),
        };

        let mut regroup: HashSet<u32> = HashSet::new();
        let mut regroup_order = Vec::<u32>::new();
        for turn in changed_turn_orders {
            if regroup.insert(*turn) {
                regroup_order.push(*turn);
            }
        }
        let mut added = HashSet::<NodeKey>::new();
        let mut changed = HashMap::<u32, Vec<NodeKey>>::new();
        let mut changed_order = Vec::<u32>::new();
        for change in changes {
            let NodeChange { previous, current } = change;
            let turn = turn_of(current);
            if previous
                .as_ref()
                .is_none_or(|before| !is_visible_chat_node(before))
            {
                added.insert(node_key(&current.key));
            }
            if structure_changed(previous.as_ref(), current) {
                if let Some(previous_turn) = previous.as_ref().and_then(|before| turn_of(before)) {
                    if regroup.insert(previous_turn) {
                        regroup_order.push(previous_turn);
                    }
                }
                if let Some(turn) = turn {
                    if regroup.insert(turn) {
                        regroup_order.push(turn);
                    }
                }
            }
            if let Some(turn) = turn {
                let keys = touch_changed(&mut changed, &mut changed_order, turn);
                push_unique(keys, node_key(&current.key));
            }
        }
        for turn in changed_turns {
            touch_changed(&mut changed, &mut changed_order, *turn);
        }

        let mut upserts = Vec::new();
        let mut removes = Vec::new();
        for turn in regroup_order.iter().copied() {
            let mut groups = self
                .turns
                .remove(&turn)
                .unwrap_or_else(|| TurnGroups::new(turn));
            let (mut group_upserts, mut group_removes) = groups.rebuild(&input, &added);
            upserts.append(&mut group_upserts);
            removes.append(&mut group_removes);
            if input.read_turn(turn).is_empty() {
                self.turns.remove(&turn);
                self.turn_order.retain(|candidate| *candidate != turn);
            } else {
                push_unique(&mut self.turn_order, turn);
                self.turns.insert(turn, groups);
            }
        }
        for turn in &changed_order {
            if !regroup.contains(turn)
                && let (Some(groups), Some(keys)) = (self.turns.get_mut(turn), changed.get(turn))
            {
                upserts.append(&mut groups.refresh(&input, keys));
            }
        }
        let reordered = input.order() != self.order.as_slice() || !regroup.is_empty();
        self.order = input.order().to_vec();
        let installed: HashSet<GroupKey> = upserts.iter().map(|group| group.key.clone()).collect();
        self.pending = if reordered || !upserts.is_empty() || !removes.is_empty() {
            Some(GroupUpdate {
                entries: reordered.then(|| self.root_entries(&input)),
                groups: GroupOperation::Apply {
                    upserts,
                    removes: removes
                        .into_iter()
                        .filter(|key| !installed.contains(key))
                        .collect(),
                },
            })
        } else {
            None
        };
    }

    fn root_entries(&self, input: &ProcessInput<'_>) -> Vec<RenderEntry> {
        let mut entries = Vec::new();
        for key in input.order() {
            let Some(turn) = read_position(input, key).turn else {
                entries.push(RenderEntry::Node {
                    key: key.clone(),
                    group_part: None,
                });
                continue;
            };
            let Some(groups) = self.turns.get(&turn) else {
                panic!("Chat grouping order is missing Turn {turn}");
            };
            entries.extend(groups.references(key).iter().cloned());
        }
        entries
    }

    /// Read pending output without advancing State.
    pub fn output(&self) -> Option<&GroupUpdate<ProcessGroupData>> {
        self.pending.as_ref()
    }
}

/// Chat's registered business grouping; presentation modes never enter its State.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessGroupDefinition;

impl ConversationGroupDefinition<ChatNode, ProcessState, ProcessGroupData>
    for ProcessGroupDefinition
{
    fn kind(&self) -> &str {
        "process-groups"
    }

    fn target(&self) -> &str {
        "chat"
    }

    fn create(&self) -> ProcessState {
        ProcessState::new()
    }

    fn update(
        &self,
        mut state: ProcessState,
        input: ConversationGroupInput<'_, ChatNode>,
    ) -> ProcessState {
        state.accept(input);
        state
    }

    fn build_groups(&self, state: &ProcessState) -> Option<GroupUpdate<ProcessGroupData>> {
        state.output().cloned()
    }
}

/// Test helper mirroring a location-free group position.
pub fn position(
    turn: Option<u32>,
    previous: Option<NodeKey>,
    next: Option<NodeKey>,
) -> GroupNodePosition {
    GroupNodePosition {
        turn,
        previous,
        next,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{
        AssistantChatData, AssistantStatus, ChatNodeData, ChatVisibility, ConversationLocation,
        StartedToolCall, ToolArgs, ToolCallHead, ToolChatData, TurnContext, TurnStatus,
    };
    use dsh_client_ui_conversation::units::u117a::groups::{
        ConversationTimelineSnapshot, TurnLocationSummary,
    };

    fn turn_context(turn: u32, status: TurnStatus) -> TurnContext {
        TurnContext {
            turn,
            status,
            start_seq: Some(1),
            start_time_ms: None,
            end_time_ms: None,
            end_reason: None,
        }
    }

    fn tool(key: &str, turn: u32) -> ChatNode {
        ChatNode {
            key: key.into(),
            anchor_seq: 2,
            location: ConversationLocation::Turn {
                turn: turn_context(turn, TurnStatus::Open),
            },
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data: ChatNodeData::ToolCall(ToolChatData {
                root: crate::units::u115a::model::ToolCallBlock::Start(StartedToolCall {
                    head: ToolCallHead {
                        call_id: key.into(),
                        parent_call_id: None,
                        name: "bash".into(),
                        turn,
                        step: 1,
                        time: 2,
                        sub_calls: vec![],
                        args: ToolArgs::sealed("{\"command\":\"pwd\"}"),
                    },
                    args_raw: "{\"command\":\"pwd\"}".into(),
                }),
            }),
        }
    }

    fn assistant(key: &str, turn: u32) -> ChatNode {
        ChatNode {
            key: key.into(),
            anchor_seq: 3,
            location: ConversationLocation::Turn {
                turn: turn_context(turn, TurnStatus::Open),
            },
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data: ChatNodeData::AssistantStep(AssistantChatData {
                status: AssistantStatus::Running,
                turn,
                step: 1,
                blocks: vec![
                    crate::units::u115a::model::AssistantBlock::reasoning("thinking"),
                    crate::units::u115a::model::AssistantBlock::text("answer"),
                ],
                time: 3,
                usage: None,
                final_node: None,
            }),
        }
    }

    #[test]
    fn reasoning_groups_until_reply_boundary() {
        let nodes = vec![
            tool("before", 1),
            assistant("assistant", 1),
            tool("after", 1),
        ];
        let order: Vec<NodeKey> = nodes
            .iter()
            .map(|node| NodeKey::new(node.key.clone()))
            .collect();
        let timeline = ConversationTimelineSnapshot {
            turn_order: vec![1],
            turns: [(
                1,
                TurnLocationSummary {
                    turn: 1,
                    steps: vec![1],
                    status: LocationStatus::Open,
                },
            )]
            .into_iter()
            .collect(),
        };
        let read_node = |key: &NodeKey| nodes.iter().find(|node| node.key == key.0).cloned();
        let read_turn = |turn: u32| {
            nodes
                .iter()
                .filter(|node| turn_of(node) == Some(turn))
                .map(|node| NodeKey::new(node.key.clone()))
                .collect()
        };
        let read_position = |key: &NodeKey| {
            let index = order.iter().position(|candidate| candidate == key)?;
            let node = nodes.iter().find(|node| node.key == key.0)?;
            Some(GroupNodePosition {
                turn: turn_of(node),
                previous: index.checked_sub(1).map(|index| order[index].clone()),
                next: order.get(index + 1).cloned(),
            })
        };
        let input = ConversationGroupInput::Replace {
            order: &order,
            timeline: &timeline,
            read_node: &read_node,
            read_turn: &read_turn,
            read_position: &read_position,
        };
        let mut state = ProcessState::new();
        state.accept(input);
        let output = state.output().expect("replace output");
        let entries = output.entries.as_ref().expect("replace entries");
        assert!(matches!(entries[0], RenderEntry::Group { .. }));
        assert!(matches!(entries[1], RenderEntry::Node { .. }));
    }
}
