//! Incremental loaded-Turn segmentation at one group-tree position.

use std::collections::BTreeMap;

use crate::units::u115a::model::{ChatGroupTree, is_at_or_outside};

use super::chat_nodes::ChatNode;

/// Loaded Turns split into consecutive segments at the Turns holding a Node at
/// one group-tree position, visible or hidden. The latest segment starts at the
/// last such Turn, or at the first loaded Turn when none is loaded.
#[derive(Clone, Debug)]
pub struct GroupTreeSegments {
    position: ChatGroupTree,
    openings: BTreeMap<u32, usize>,
    latest_opening: Option<u32>,
    latest_start: Option<u32>,
}

impl GroupTreeSegments {
    /// Create a tracker for the group-tree position whose Nodes open a segment.
    pub fn new(position: ChatGroupTree) -> Self {
        Self {
            position,
            openings: BTreeMap::new(),
            latest_opening: None,
            latest_start: None,
        }
    }

    /// Account one Node change; `previous` is absent for addition and `next`
    /// is absent for removal.
    pub fn track(&mut self, previous: Option<&ChatNode>, next: Option<&ChatNode>) {
        let before = self.opening_turn(previous);
        let after = self.opening_turn(next);
        if before == after {
            return;
        }
        if let Some(before) = before
            && self.adjust(before, -1) == 0
            && Some(before) == self.latest_opening
        {
            self.latest_opening = self.last_opening_turn();
        }
        if let Some(after) = after {
            self.adjust(after, 1);
            if self.latest_opening.is_none_or(|latest| after > latest) {
                self.latest_opening = Some(after);
            }
        }
    }

    /// Test latest-segment membership as of the last `settle`.
    pub fn in_latest(&self, turn: Option<u32>) -> bool {
        turn.is_some() && self.latest_start.is_some() && turn >= self.latest_start
    }

    /// Move the latest segment start for the currently loaded Turns.
    /// Returns loaded Turns that entered or left the latest segment, ascending.
    pub fn settle(&mut self, turn_order: &[u32]) -> Vec<u32> {
        let previous = self.latest_start;
        let start = self.latest_opening.or_else(|| turn_order.first().copied());
        if start == previous {
            return Vec::new();
        }
        self.latest_start = start;
        let bounded = previous.is_some() && start.is_some();
        let (low, high) = if bounded {
            let previous = previous.expect("bounded previous");
            let start = start.expect("bounded start");
            (Some(previous.min(start)), Some(previous.max(start)))
        } else {
            (None, None)
        };
        let first = match low {
            Some(low) => turn_order.partition_point(|turn| *turn < low),
            None => 0,
        };
        let mut changed = Vec::new();
        for turn in &turn_order[first..] {
            if high.is_some_and(|high| *turn >= high) {
                break;
            }
            changed.push(*turn);
        }
        changed
    }

    fn opening_turn(&self, node: Option<&ChatNode>) -> Option<u32> {
        let node = node?;
        if !is_at_or_outside(node.group_tree, self.position) {
            return None;
        }
        node.location.coordinates().0
    }

    fn last_opening_turn(&self) -> Option<u32> {
        self.openings.keys().next_back().copied()
    }

    /// Returns the Turn's opening count after the change; zero removes the Turn.
    fn adjust(&mut self, turn: u32, delta: isize) -> usize {
        let current = self.openings.get(&turn).copied().unwrap_or(0) as isize;
        let next = current + delta;
        if next > 0 {
            self.openings.insert(turn, next as usize);
            next as usize
        } else {
            self.openings.remove(&turn);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::ChatVisibility;
    use crate::units::u116c::chat_nodes::{ChatNode, ChatNodeData};
    use crate::units::u116c::framework::{ConversationLocation, LocationStatus, TurnLocation};
    use serde_json::json;

    fn node(turn: u32, group: Option<ChatGroupTree>) -> ChatNode {
        ChatNode {
            key: "k".into(),
            kind: "inherited-history".into(),
            id: "id".into(),
            target: "chat".into(),
            anchor_seq: 0.0,
            location: ConversationLocation::Turn {
                turn: TurnLocation::bare(turn, LocationStatus::Open),
            },
            visibility: ChatVisibility::Visible,
            group_tree: group,
            data: ChatNodeData::InheritedHistory(json!(null)),
        }
    }

    #[test]
    fn opening_counts_track_replacement_and_removal() {
        let mut segments = GroupTreeSegments::new(ChatGroupTree::Exchange);
        let one = node(1, Some(ChatGroupTree::Exchange));
        let outside = node(1, None);
        segments.track(None, Some(&one));
        assert_eq!(segments.settle(&[1, 2, 3]), vec![1, 2, 3]);
        assert!(segments.in_latest(Some(2)));
        segments.track(Some(&one), Some(&outside));
        assert_eq!(segments.settle(&[1, 2, 3]), Vec::<u32>::new());
    }
}
