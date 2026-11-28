//! Migration unit `u026a`: model-facing `schedule_create`, `schedule_list`,
//! `schedule_view`, and `schedule_edit` tools over the Host Schedule service.
//!
//! The TypeScript plugin's Host dependencies are represented by the narrow
//! [`types::ScheduleServiceFacade`], [`types::ScheduleToolCaller`], and
//! [`registration`] registry seams
//! because the Host Schedule service, Agent registry, scoped tool registry,
//! system-prompt service, and Cordis scope runtime are owned by other migration units. This module
//! implements the complete unit-owned behavior: exact schemas and copy, input
//! validation, caller/delegation gating, target resolution, service result
//! projection, privacy-preserving error conversion, deterministic rendering,
//! generic pending cards, concurrency metadata, and prompt-guidance visibility.

pub mod copy;
pub mod registration;
pub mod schema;
pub mod time;
pub mod toolset;
pub mod types;

pub use copy::*;
pub use registration::{
    RegistrationDisposer, ScheduleRegistrationError, ScheduleScopeKey, ScheduleSystemPromptSection,
    ScheduleToolRegistration, ScheduleToolsMount, ScopedToolRegistryFacade,
    SystemPromptRegistryFacade, register_schedule_tools,
};
pub use schema::{
    CALLER_ERROR_CODES, CREATE_ERROR_CODES, EDIT_ERROR_CODES, LIST_ERROR_CODES,
    create_output_schema, create_parameters, edit_output_schema, edit_parameters,
    list_output_schema, list_parameters, validate_json_schema, view_output_schema, view_parameters,
};
pub use time::{ScheduleTimeFormatError, format_schedule_local_time, rrule_time_zone};
pub use toolset::{
    GenericCallView, ScheduleToolDefinition, ScheduleToolInvokeError, ScheduleToolset,
    model_task_value, render_value, target_for,
};
pub use types::*;

#[cfg(test)]
mod unit_tests;
