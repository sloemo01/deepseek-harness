//! Migration unit `u105c` for `packages/ptc-runtime/ptc-runtime-node/src/imports`.
//!
//! This unit owns runner-local import interception: evaluation-ended error
//! classification, synchronous module-hook state and generated export bridges,
//! and the VM-module cache/linking policy. JavaScript object instantiation is
//! deliberately isolated behind evaluator engine adapters; this module keeps
//! all policy decisions native and testable.

pub mod evaluation_ended;
pub mod module_hooks;
pub mod vm_modules;

pub use evaluation_ended::ImportEvaluationEndedError;
pub use module_hooks::{ModuleHookResolution, ModuleHooksImportLoader, path_to_file_url_href};
pub use vm_modules::{
    ModuleUrl, ResolveFnOutput, VmImportResult, VmModuleImportLoader, VmModuleKind, VmModuleRecord,
    VmNativeImportLoader, is_source_module, parse_module_url, resolve_import,
};
