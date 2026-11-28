//! Exact port of `conversation-nodes/group-tree-segments.ts`.
//!
//! Loaded Turns split into consecutive segments at the Turns holding a Node at
//! one group-tree position, visible or hidden. Node changes update per-Turn
//! counts without scanning the loaded Nodes.

use std::collections::BTreeMap;

use super::model::{ChatConversationViewNode, ChatGroupTree, is_at_or_outside};

/// Segment index over the loaded Turns for one group-tree position.
#[derive(Debug, Default)]
pub struct GroupTreeSegments {
    position: Option<ChatGroupTree>,
    /// Opening Node count by owning Turn.
    openings: BTreeMap<u32, u32>,
    latest_opening: Option<u32>,
    latest_start: Option<u32>,
}

impl GroupTreeSegments {
    /// @param position - group-tree position whose Nodes open a segment.
    pub fn new(position: ChatGroupTree) -> Self {
        Self {
            position: Some(position),
            openings: BTreeMap::new(),
            latest_opening: None,
            latest_start: None,
        }
    }

    /// Account one Node change.
    pub fn track(
        &mut self,
        previous: Option<&ChatConversationViewNode>,
        next: Option<&ChatConversationViewNode>,
    ) {
        let before = self.opening_turn(previous);
        let after = self.opening_turn(next);
        if before == after {
            return;
        }
        if let Some(turn) = before {
            if self.adjust(turn, -1) == 0 && Some(turn) == self.latest_opening {
                self.latest_opening = self.last_opening_turn();
            }
        }
        if let Some(turn) = after {
            self.adjust(turn, 1);
            if self.latest_opening.is_none() || turn > self.latest_opening.unwrap_or(0) {
                self.latest_opening = Some(turn);
            }
        }
    }

    /// Test latest-segment membership as of the last `settle`.
    pub fn in_latest(&self, turn: Option<u32>) -> bool {
        match (turn, self.latest_start) {
            (Some(turn), Some(start)) => turn >= start,
            _ => false,
        }
    }

    /// Move the latest segment start for the currently loaded Turns.
    ///
    /// @returns loaded Turns that entered or left the latest segment, ascending.
    pub fn settle(&mut self, turn_order: &[u32]) -> Vec<u32> {
        let previous = self.latest_start;
        let start = self.latest_opening.or_else(|| turn_order.first().copied());
        if start == previous {
            return Vec::new();
        }
        self.latest_start = start;
        let bounded = previous.is_some() && start.is_some();
        // Unbounded bounds behave as infinite: low admits every turn, high never breaks.
        let low = if bounded { previous.min(start) } else { None };
        let high = if bounded { previous.max(start) } else { None };
        let begin = match low {
            Some(low) => turn_order
                .iter()
                .rposition(|turn| *turn < low)
                .map(|position| position + 1)
                .unwrap_or(0),
            None => 0,
        };
        let mut changed = Vec::new();
        for turn in &turn_order[begin..] {
            if let Some(high) = high {
                if *turn >= high {
                    break;
                }
            }
            changed.push(*turn);
        }
        changed
    }

    fn opening_turn(&self, node: Option<&ChatConversationViewNode>) -> Option<u32> {
        let node = node?;
        let position = self.position?;
        if !is_at_or_outside(node.group_tree, position) {
            return None;
        }
        node.location.coordinates().0
    }

    fn last_opening_turn(&self) -> Option<u32> {
        self.openings.keys().next_back().copied()
    }

    /// @returns the Turn's opening count after the change; zero removes the Turn.
    fn adjust(&mut self, turn: u32, delta: i64) -> u32 {
        let current = self.openings.get(&turn).copied().unwrap_or(0) as i64;
        let next = current + delta;
        if next > 0 {
            self.openings.insert(turn, next as u32);
            next as u32
        } else {
            self.openings.remove(&turn);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u122c::model::{
        ChatLocation, ChatLocationStatus, ChatTurnLocation, ChatVisibility,
    };
    use dsh_prelude::serde_json::json;

    fn node(key: &str, turn: u32, tree: Option<ChatGroupTree>) -> ChatConversationViewNode {
        ChatConversationViewNode {
            key: key.into(),
            kind: "user".into(),
            id: key.into(),
            anchor_seq: turn as f64,
            location: ChatLocation::Turn(ChatTurnLocation {
                turn,
                start: None,
                end: None,
                status: ChatLocationStatus::Open,
            }),
            visibility: ChatVisibility::Visible,
            group_tree: tree,
            data: json!({}),
        }
    }

    #[test]
    fn segments_settle_tracks_latest_exchange() {
        let mut segments = GroupTreeSegments::new(ChatGroupTree::Exchange);
        let opening = node("a", 1, Some(ChatGroupTree::Exchange));
        segments.track(None, Some(&opening));
        let changed = segments.settle(&[1, 2, 3]);
        // The first settle moves the start from "none": every loaded Turn
        // enters the latest segment, matching the unbounded-bounds oracle.
        assert_eq!(changed, vec![1, 2, 3]);
        assert!(segments.in_latest(Some(1)));
        assert!(segments.in_latest(Some(3)));
        assert!(!segments.in_latest(None));

        // A newer opening moves the start; the middle turns leave the latest segment.
        let newer = node("b", 3, Some(ChatGroupTree::Exchange));
        segments.track(None, Some(&newer));
        let changed = segments.settle(&[1, 2, 3]);
        assert_eq!(changed, vec![1, 2]);
        assert!(!segments.in_latest(Some(2)));
        assert!(segments.in_latest(Some(3)));

        // Removing the newer opening falls back to the earlier one: both
        // turns between the old and new starts re-enter the latest segment,
        // matching the oracle's bounded scan of [low, high).
        segments.track(Some(&newer), None);
        let changed = segments.settle(&[1, 2, 3]);
        assert_eq!(changed, vec![1, 2]);
        assert!(segments.in_latest(Some(1)));
        assert!(segments.in_latest(Some(3)));
    }
}
