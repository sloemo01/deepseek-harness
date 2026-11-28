//! Migration unit `u032b` for `packages/plan/plan-mode`.
//!
//! Implements the plan projection's durable fold and wire view, exact plan-mode
//! configuration validation, the `ctx.planMode` pending-selection state
//! machine, `/plan` command behavior, prompt-section text, and the
//! `exit_plan_mode` review flow. Cross-lane runtime seams are intentionally
//! narrow traits in `controller.rs`; see `README.md` in this directory.

mod controller;
mod error;
mod projection;
mod types;

pub use controller::{
    APPROVE_LABEL, EXIT_DESCRIPTION, EXIT_PLAN_MODE, ExitPlanModeArgs,
    ExitPlanModeCallPresentation, ExitPlanModeFailure, ExitPlanModeResult, ExitPlanModeToolSpec,
    KEEP_PLANNING_LABEL, PLAN_COMMAND_DEFINITION_ID, PLAN_COMMAND_DESCRIPTION,
    PLAN_COMMAND_INPUT_HINT, PLAN_COMMAND_NAME, PLAN_COMMAND_SPEC, PlanCommandInputSpec,
    PlanCommandResult, PlanCommandSpec, PlanModeConfig, PlanModeController, PlanModeGet,
    PlanModeSetOutcome, PlanPromptSectionSpec, PlanReviewChannel, PlanReviewOption,
    PlanReviewQuestion, PlanReviewRequest, PlanSessionFacade, REVIEW_ID, TurnConcluder,
    UserQuestionFailure, exit_plan_mode_output_schema, exit_plan_mode_output_value,
    exit_plan_mode_parameters_schema, exit_plan_mode_rendered_output, exit_plan_mode_tool_spec,
    first_heading, present_exit_plan_mode_call, present_exit_plan_mode_result,
    prompt_section_specs, register_prompt_sections, resolve_config, resolve_config_value,
    valid_exit_plan_markdown,
    validate_exit_plan_args,
};
pub use error::{PlanModeError, PlanModeErrorCode};
pub use projection::{
    CommandSettlement, PLAN_MODE_EVENT_TYPE, PLAN_PROJECTION_DEFINITION, PLAN_PROJECTION_KEY,
    PLAN_PROJECTION_STATE_VERSION, PlanProjectionDefinition, PlanProjectionEvent,
    apply_plan_projection, decode_projection_event, fold_plan_events, fold_plan_mode,
    parse_plan_projection, parse_plan_unit_state, plan_mode_event_data, plan_projection_view,
};
pub use types::{
    CommandId, MessageId, PlanContentBlock, PlanMessageSource, PlanProjection,
    PlanReviewAnswerEntry, PlanReviewAnswers, PlanSessionKey, PlanUnitState, PlanUserMessage,
    RunningPlanCommand, plan_unit_initial_state,
};

#[cfg(test)]
mod tests;
