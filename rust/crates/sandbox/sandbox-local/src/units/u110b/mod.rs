//! Migration unit `u110b` for `packages/sandbox/sandbox-local`.
//!
//! Implements the local process-confinement provider: exact bwrap, Landlock,
//! Seatbelt, and windows-acl profile argv dialects; operator runner validation;
//! platform-chain selection and functional probes; runner denial/failure
//! metadata; and windows-acl per-workspace/per-session grant ownership behind
//! the crate-local ACL capability seam.

mod profiles;
mod provider;

pub use profiles::{
    bwrap_profile_args, landlock_profile_args, sbpl_string, seatbelt_profile_args,
    workspace_writable_roots, writable_roots,
};
pub use provider::{
    AclDiagnosisSkillRegistrar, AclGrantFactory, AclWriteGrant, Config,
    InstallAdjacentWindowsAclRunnerLocator, LAUNCHER_BIN, LAUNCHER_FAILURE_EXIT, LocalConfinedArgv,
    LocalSandbox, LocalSandboxError, LocalSandboxPlatformIntegrations, LocalSandboxPolicy,
    LocalSandboxProvider, PreparationCause, PreparationErrorCode, ProbeEnforcement, Runner,
    RunnerFailureRule, SandboxInternals, WINDOWS_ACL_RUNNER_FAILURE_EXIT, WindowsAclRunnerLocator,
};
