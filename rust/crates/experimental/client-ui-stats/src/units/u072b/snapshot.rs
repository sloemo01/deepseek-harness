//! View target builder turning published nodes into turn rows.
//! Mirrors `stats-snapshot-builder.ts`.
//!
//! The TypeScript original registers the builder into the cordis
//! `uiConversation` view registry; the native rewrite keeps the incremental
//! builder itself platform-neutral here so the conversation-view host can
//! drive it through `replace`/`apply` exactly as the browser client does.

use std::collections::BTreeMap;

use crate::units::u072b::aggregate::build_turns;
use crate::units::u072b::contract::{StatsSnapshot, StatsViewNode};

/// The `stats` target every Definition publishes into.
pub const TARGET: &str = "stats";

/// Stable snapshot used before a Session assembled any performance node.
pub fn empty_stats_snapshot() -> StatsSnapshot {
    StatsSnapshot {
        turns: vec![],
        step_count: 0,
    }
}

/// Incremental builder over the target's materialized nodes.
///
/// Nodes are keyed by their view key; `replace` swaps the full node set while
/// `apply` upserts a delta, both returning a freshly assembled snapshot.
pub struct StatsSnapshotBuilder {
    nodes: BTreeMap<String, StatsViewNode>,
    current: StatsSnapshot,
}

impl Default for StatsSnapshotBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl StatsSnapshotBuilder {
    pub fn new() -> Self {
        StatsSnapshotBuilder {
            nodes: BTreeMap::new(),
            current: empty_stats_snapshot(),
        }
    }

    /// Snapshot published before any node arrives.
    pub fn empty(&self) -> StatsSnapshot {
        empty_stats_snapshot()
    }

    /// Swap the complete materialized node set and rebuild the snapshot.
    pub fn replace(&mut self, nodes: &[StatsViewNode]) -> StatsSnapshot {
        self.nodes.clear();
        for node in nodes {
            self.nodes.insert(node.key.clone(), node.clone());
        }
        self.snapshot()
    }

    /// Upsert changed nodes and rebuild the snapshot; empty deltas keep the
    /// current snapshot object.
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
        let turns = build_turns(self.nodes.values());
        let step_count = turns.iter().map(|turn| turn.steps.len()).sum();
        self.current = StatsSnapshot { turns, step_count };
        self.current.clone()
    }
}
