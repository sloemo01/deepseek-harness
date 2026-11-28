//! Migration unit `u157a` for `packages/client/ui-agent-team`.
//!
//! Native GPUI port of the Agent teamwork browser surfaces: the Session-panel
//! shared-task board and progress (`TeamBoard.tsx`), historical `/team` command
//! row (`TeamCommandRow.tsx`), model-menu mode summary and settings pane
//! (`TeamModeToggle.tsx`), shell-level disable confirmation
//! (`TeamDisableConfirmation.tsx`), fold store (`team-board-store.ts`), locale
//! dictionaries (`locales.ts`), and plugin mounting contract (`mount.ts`).
//!
//! Cross-lane services (the native slot registry, session projections, and the
//! `remote.agentTeams` RPC domain) are represented by the narrow traits and
//! snapshot/callback facades in [`integration`] and [`views`]. They preserve
//! the oracle's wire result contract and registration metadata without
//! inventing ownership in this crate.

pub mod copy;
pub mod integration;
mod locales_data;
pub mod model;
pub mod store;
pub mod style;
pub mod types;
pub mod views;

pub use copy::{LOCALE_NAMESPACE, TeamCopy, TeamKey};
pub use integration::{
    AgentTeamBridge, AgentTeamPluginDeps, AgentTeamPluginEffects, AgentTeamSurface,
    AgentTeamsRemote, INJECT, LocaleRegistry, SlotRegistry, apply, host_apply,
    register_agent_team_ui,
};
pub use model::{FOLD_LIMIT, ModeSelection, TaskDotState};
pub use store::{SnapshotStore, TeamBoardState, TeamBoardStore, create_disable_request_store};
pub use types::{
    CommandOutcome, ModelSelectionProjection, TeamCommandNode, TeamDisableRequest, TeamProjection,
    TeamSessionEligibility, TeamTaskStatus, TeamTaskView,
};
pub use views::{
    MotionClock, TeamBoardActions, TeamBoardView, TeamCommandRowView, TeamDisableActions,
    TeamDisableConfirmationView, TeamModePaneActions, TeamModePaneView, TeamModeSummaryView,
    state_dot, team_mode_summary, team_progress,
};
