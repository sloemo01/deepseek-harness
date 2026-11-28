//! Migration unit `u086b`: compiler-independent model and model-driven emitter.

pub mod emitter;
pub mod model;

pub use emitter::{
    FaceModelEmitter, ModelEmitResult, RemoteModelEmitResult, TypertEmitError,
    allocate_remote_import_names, contains_bytes, context_boundary_key, invocation_boundary_roots,
    package_export_specifier, parameter_boundary_key, quote, remote_imports,
    render_remote_property_name, result_boundary_key, safe_identifier, strict_codec,
    uplink_boundary_key,
};
pub use model::*;

// `index.ts` projects the model-driven public API as one surface. The native
// migration keeps ownership by unit while preserving those re-exports here.
pub use crate::units::u086c::{
    ToolSchemaError, TypeGraphRenderError, TypeGraphRenderer, WorkspaceEmitResult,
    WorkspaceTypertGenerator, WorkspaceTypertGeneratorOptions, find_workspace_root,
    project_tool_schema,
};
