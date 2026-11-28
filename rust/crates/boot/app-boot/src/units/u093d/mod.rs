//! Runtime profile package resolution owned by migration unit `u093d`.
//!
//! This is the native Rust counterpart of `profile-resolution/*` in the
//! TypeScript boot package. The TypeScript implementation patched Node's
//! private ESM/CommonJS loader methods. The native implementation keeps the
//! same immutable resolution generations, routing rules, replacement failure
//! policy, moved-link relocation, package metadata lookup, and worker handoff,
//! while exposing resolution as explicit Rust methods instead of monkey-patching
//! a JavaScript runtime.

pub mod legacy_links;
pub mod resolver;
pub mod service;
pub mod worker_bootstrap;

pub use legacy_links::{
    is_packaged_executable, real_module_directory, real_module_directory_with_packaged,
    real_module_file, real_module_file_with_packaged,
};
pub use resolver::{
    ModuleFormat, ResolutionError, ResolutionReplaceError, ResolutionRestartRequired,
    ResolveResult, RuntimeInterception, WorkerResolutionRegistration, bare_package_name,
    inherited_worker_resolution, install_runtime_interception, register_worker_resolution,
};
pub use service::{
    LocalizedText, PluginLocalizedMeta, PluginPackage, PluginPackages, PluginPackagesConfig,
    PluginPackagesPlugin, package_dir_from_parent, read_package,
};
pub use worker_bootstrap::install_inherited_worker_resolution;
