//! Turn/group model shared by the layout fold, the search index, and the
//! timeline projection. The TypeScript original declares these inside
//! `layout.ts`; the Rust port lifts them so consumers do not depend on the
//! fold itself.

use super::types::TrajectoryCellProps;

/// One Message or Step group inside a turn.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryGroupModel {
    /// The localized group title.
    pub title: String,
    /// Wall-span description, when the group carries timed records.
    pub description: Option<String>,
    /// The expanded cells.
    pub cells: Vec<TrajectoryCellProps>,
}

/// One sticky turn, or a standalone compaction section between turns.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryTurnModel {
    /// The 1-based turn number, or `None` between turns.
    pub turn: Option<u32>,
    /// The Message/Step groups.
    pub groups: Vec<TrajectoryGroupModel>,
}
