//! Same-session goal domain: event-sourced state, compare-and-set mutations,
//! and process-local continuation activation.
//!
//! Rust port of `packages/goal/goal/src` (`types.ts`, `domain.ts`, `fold.ts`,
//! `runtime.ts`, `index.ts`).

pub mod fold;
pub mod service;
pub mod types;

pub use fold::{
    GoalEvent, GoalFoldState, apply_goal_change, apply_goal_event, apply_goal_projection,
    decode_goal_change, empty_goal_fold_state, fold_goal, goal_change_ref, goal_source,
};
pub use service::{
    GoalAgent, GoalAgentRegistry, GoalProjectionStore, GoalService, GoalServiceConfig,
    resolve_block_reason, resolve_max_goal_rounds, resolve_objective,
};
pub use types::*;
