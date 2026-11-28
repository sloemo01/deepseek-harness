//! Migration unit `u132c`: trajectory snapshot builder and tool definition.
//!
//! Native port of `trajectory-snapshot-builder.ts` and
//! `trajectory-tool-definition.ts`. The modules consume the exact contract
//! facade owned by `u132b` and remain UI-platform neutral.

pub mod snapshot_builder;
pub mod tool_definition;

pub use snapshot_builder::{
    StepHeaders, TrajectorySnapshotBuilder, TrajectoryViewDefinition,
    register_trajectory_conversation_view,
};
pub use tool_definition::{
    DispatchData, ToolDefinitionStartError, ToolState, TrajectoryToolDefinition, accepts_edge,
    fallback_state, interruption, project_call, register_trajectory_tool_definition, root_call,
    root_result, update_dispatch,
};

#[cfg(test)]
mod tests;
