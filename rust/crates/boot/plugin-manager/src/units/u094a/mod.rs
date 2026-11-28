//! Native Rust implementation of plugin management behavior owned by `u094a`.
//!
//! Process/package-manager execution is isolated behind small traits in
//! `operations`; spec parsing, registry planning, failure attribution, version
//! filtering, build approvals, patch decisions, and diagnostic wire contracts
//! are implemented natively and tested here.

pub mod build_approval;
pub mod diagnostic;
pub mod git_transport;
pub mod install_failure;
pub mod install_spec;
pub mod operations;
pub mod patch;
pub mod registry;
pub mod run_tree;
pub mod types;
pub mod versions;

pub use build_approval::{
    approve_builds, blocked_build_names, carries_credential, read_pending_builds,
    record_pending_builds,
};
pub use diagnostic::{PluginOperationRecord, parse_plugin_operation_record};
pub use git_transport::{choose_git_transport_with, ssh_git_spec};
pub use install_failure::{InstallFailureFacts, classify_install_failure};
pub use install_spec::{
    InvalidInstallSpecError, ParsedInstallSpec, dependency_spec, parse_install_spec,
    pinned_git_origin,
};
pub use operations::{
    BundleActivationDecision, ManagerFailure, PluginManagerState, ProfileSnapshot,
    decide_bundle_activation, operation_error,
};
pub use patch::{EnabledPatchEdit, flatten_entries, plugin_enabled_patch};
pub use registry::{
    NPMMIRROR_REGISTRY, OFFICIAL_NPM_REGISTRY, PluginRegistries, Registry,
    RegistryFailureAttribution, attribute_failure, normalize_registry, registry_plan,
};
pub use run_tree::{RunTree, leads_own_group, tree_alive_with};
pub use types::*;
pub use versions::{PublishedVersion, VersionFacts, newer_versions, version_facts};
