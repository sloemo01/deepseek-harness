//! Migration unit `u022b`: the `present` deliverables tool, ported from
//! `packages/deliverables/tool-present/src/index.ts` and `types.ts`.
//!
//! The tool declares existing files as final user deliverables. Its model-
//! facing contract (name, description, compiled parameter/output schemas,
//! renderer text) lives in [`schema`]; the execution body and the durable
//! `deliverables/presented` commit live in [`tool`]; the injected-service
//! surfaces are narrow cross-lane facades in [`facades`] documented there.
//!
//! Integration wiring notes:
//! - register [`tool::PresentTool::execute`] as the body of a tool defined
//!   with [`schema::TOOL_NAME`], [`schema::TOOL_DESCRIPTION`],
//!   [`schema::parameter_json_schema`], [`schema::output_json_schema`], and
//!   [`schema::render_output`];
//! - call [`tool::PresentTool::on_tool_result`] from the `tools/result`
//!   listener with the result's error flag;
//! - implement the [`facades`] traits as thin adapters over `ctx.fs`,
//!   `ctx.workingDirectory`, `ctx.agents`, and the Session once those lanes
//!   land.

pub mod errors;
pub mod facades;
pub mod schema;
pub mod tool;
pub mod types;

pub use errors::{HarnessError, PresentFailure};
pub use facades::{
    EnsureWorkingDirectoryFn, PresentToolResultObserver, apply, present_tool_definition,
};
pub use schema::{
    INJECT, PLUGIN_NAME, TOOL_DESCRIPTION, TOOL_NAME, output_json_schema, parameter_json_schema,
    render_output,
};
pub use tool::{Config, PresentTool};
pub use types::{
    DELIVERABLES_PRESENTED_EVENT, DeliverablesPresented, PresentArgs, PresentOutput, PresentedFile,
};

#[cfg(test)]
mod tests;
