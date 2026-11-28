//! Migration unit `u086c`: graph renderer, tool-schema projection, workspace orchestration, worker contract, and tsdown-facing state machine.

pub mod renderer;
pub mod tool_schema;
pub mod tsdown_plugin;
pub mod worker;
pub mod workspace;

pub use renderer::{
    TypeGraphRenderError, TypeGraphRenderer, needs_array_parentheses, node_signatures,
    quote as render_quote, render_property_name,
};
pub use tool_schema::{ToolSchemaError, project_tool_schema};
pub use tsdown_plugin::{
    DecoratorPlugin, DecoratorTransformError, DecoratorTransformResult, GenerationOutcome,
    TypertPlugin, TypertPluginMode, TypertPluginOptions, TypertWorkerError, decorator_plugin,
    parse_worker_response, typert_plugin,
};
pub use worker::{
    WorkspaceWorkerRequest, WorkspaceWorkerRequestError, WorkspaceWorkerResponse,
    parse_worker_request, respond, run_worker,
};
pub use workspace::{
    DiscoveredTypertPackage, TypertAnalysisError, WorkspaceEmitResult, WorkspaceTypertGenerator,
    WorkspaceTypertGeneratorOptions, find_workspace_root, has_typert_export,
    write_package_artifacts, write_workspace_artifacts,
};
