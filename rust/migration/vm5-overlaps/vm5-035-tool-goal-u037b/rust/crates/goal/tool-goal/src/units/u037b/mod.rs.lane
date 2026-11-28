//! `goal` tool contract: model-facing goal reads, creation, updates, authority,
//! compact output, generic presentation, and terminal-round wrap-up context.
//!
//! Ported from `packages/goal/tool-goal/src/{authority,index,wrapup}.ts`.

mod authority;
#[cfg(test)]
mod tests;
mod tool;
mod types;
mod wrapup;

pub use authority::{
    GOAL_TOOL_AGENT_REQUIRED, GOAL_TOOL_AUTHORITY_REQUIRED, GOAL_TOOL_DRIVER_REQUIRED,
    completion_authority, goal_tool_execution, reject, require_direct_human, some_open_turn_event,
};
pub use tool::{
    CREATE_DESCRIPTION, CREATE_GOAL_TOOL_NAME, CreateGoalArgs, GET_DESCRIPTION, GET_GOAL_TOOL_NAME,
    GOAL_TOOL_BLOCK_THRESHOLD, GOAL_TOOL_INVALID_UPDATE, GOAL_TOOL_RESUME_PAUSED,
    GoalToolDispatcher, GoalToolPlugin, PLUGIN_INJECT, PLUGIN_NAME,
    SystemPromptSectionContribution, TOOL_GOAL_SECTION_NAME, TOOL_GOAL_SECTION_ORDER,
    TOOL_GOAL_SECTION_RETIREMENT, UPDATE_GOAL_TOOL_NAME, UpdateAction, UpdateGoalArgs, apply,
    create_goal_parameters, get_goal_parameters, goal_output_schema, goal_ref, goal_tool_specs,
    goal_value, guidance, has_round_cap, has_text, normalize_loader_config, parse_create_goal_args,
    parse_get_goal_args, parse_update_goal_args, present, present_create_goal_call,
    present_get_goal_call, present_update_goal_call, render_goal_output, resolve_config,
    system_prompt_section, tool_goal_notice_source, update_goal_parameters,
    validate_create_goal_args, validate_get_goal_args, validate_update_goal_args,
};
pub use types::{
    AgentHandle, AgentStatus, Config, ContentBlock, CreateGoalRequest, EditGoalRequest,
    GenericCallView, GoalActivation, GoalAgentAuthority, GoalBlockReason, GoalDomain, GoalPhase,
    GoalRef, GoalToolAuthority, GoalToolConfigError, GoalToolExecution, GoalToolHost, GoalToolSpec,
    GoalToolSuccess, GoalToolValue, GoalValue, GoalView, HarnessError, MAX_SAFE_INTEGER,
    MessageSource, ResolvedConfig, SessionEvent, SessionOrigin, ToolRunContext, UserMessage,
    bound_context_summary, create_user_message,
};
pub use wrapup::render_wrapup_context;
