//! View target builder turning published conversation nodes into statistics
//! turn rows.
//!
//! This is the direct native port of `stats-snapshot-builder.ts`: incremental
//! upserts keep insertion order, an empty upsert republishes the current
//! snapshot without recomputation, and every materialized snapshot rebuilds
//! turns through the exact aggregate reducer.

use indexmap::IndexMap;

use super::aggregate::build_turns;
use super::contract::{StatsSnapshot, StatsViewNode};
use super::definition::TARGET;

/// Stable snapshot used before a Session assembled any performance node.
pub fn empty_stats_snapshot() -> StatsSnapshot {
    StatsSnapshot {
        turns: Vec::new(),
        step_count: 0.0,
    }
}

/// Incremental builder over the target's materialized nodes.
#[derive(Clone, Debug)]
pub struct StatsSnapshotBuilder {
    nodes: IndexMap<String, StatsViewNode>,
    current: StatsSnapshot,
}

impl Default for StatsSnapshotBuilder {
    fn default() -> Self {
        Self {
            nodes: IndexMap::new(),
            current: empty_stats_snapshot(),
        }
    }
}

impl StatsSnapshotBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Empty snapshot exposed by the source builder before the first input.
    pub fn empty(&self) -> StatsSnapshot {
        empty_stats_snapshot()
    }

    /// Replace the complete materialized node window.
    pub fn replace(&mut self, nodes: &[StatsViewNode]) -> StatsSnapshot {
        self.nodes.clear();
        for node in nodes {
            self.nodes.insert(node.key.clone(), node.clone());
        }
        self.snapshot()
    }

    /// Apply incremental node upserts. As in the source, an empty upsert batch
    /// returns the current snapshot unchanged and performs no aggregate pass.
    pub fn apply(&mut self, upserts: &[StatsViewNode]) -> StatsSnapshot {
        if upserts.is_empty() {
            return self.current.clone();
        }
        for node in upserts {
            self.nodes.insert(node.key.clone(), node.clone());
        }
        self.snapshot()
    }

    fn snapshot(&mut self) -> StatsSnapshot {
        let turns = build_turns(self.nodes.values().cloned());
        self.current = StatsSnapshot {
            step_count: turns.iter().map(|turn| turn.steps.len() as f64).sum(),
            turns,
        };
        self.current.clone()
    }
}

/// The `stats` target definition every statistics Definition publishes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatsViewDefinition {
    pub target: &'static str,
}

pub const STATS_VIEW_DEFINITION: StatsViewDefinition = StatsViewDefinition { target: TARGET };

/// Narrow registry seam for the sibling conversation-view lane.
pub trait StatsConversationViewRegistry {
    fn register_stats_view(&mut self, definition: StatsViewDefinition);
}

/// Register the target builder through the native registry facade.
pub fn register_stats_conversation_view(registry: &mut impl StatsConversationViewRegistry) {
    registry.register_stats_view(STATS_VIEW_DEFINITION);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u072a::contract::{
        ConversationLocation, StatsContribution, StatsStepMetrics,
    };

    fn node(key: &str, turn: f64, step: f64) -> StatsViewNode {
        StatsViewNode {
            key: key.into(),
            kind: super::super::definition::STEP_KIND.into(),
            id: format!("{turn}:{step}"),
            target: TARGET.into(),
            anchor_seq: step,
            location: ConversationLocation::Unresolved,
            data: StatsContribution::Step {
                metrics: StatsStepMetrics {
                    turn,
                    step,
                    context: Some(1.0),
                    start_time: Some(10.0),
                    ..Default::default()
                },
            },
        }
    }

    #[test]
    fn builder_replaces_upserts_and_preserves_node_order() {
        let mut builder = StatsSnapshotBuilder::new();
        assert_eq!(builder.empty().step_count, 0.0);
        let first = builder.replace(&[node("b", 2.0, 1.0), node("a", 1.0, 1.0)]);
        assert_eq!(first.step_count, 2.0);
        assert_eq!(
            first.turns.iter().map(|turn| turn.turn).collect::<Vec<_>>(),
            vec![1.0, 2.0]
        );
        let unchanged = builder.apply(&[]);
        assert_eq!(unchanged.step_count, 2.0);
        let grown = builder.apply(&[node("c", 3.0, 1.0)]);
        assert_eq!(grown.step_count, 3.0);
    }
}
