//! Migration unit `u108c` for `packages/sandbox/sandbox-windows-acl`.
//!
//! Product orchestration layer: provider-lifetime write grants, the high-level
//! sandbox lifecycle (validation, token/grant initialization, spawn, cleanup),
//! restricted-process spawn facade, and bundled ACL diagnosis skill extraction
//! plus provider implementation.

#[cfg(windows)]
pub mod native_windows;
pub mod runner_runtime;
pub mod sandbox;
pub mod skill;
pub mod spawn;
pub mod write_grant;

#[cfg(windows)]
pub use native_windows::{native_sandbox, native_write_grant, run_runner_native};
pub use runner_runtime::{
    RunnerArgs, RunnerOutput, SUBPROCESS_CONTROL_ENV, SUBPROCESS_CONTROL_FD,
    execute_runner_captured, parse_runner_args, run_runner,
};
pub use sandbox::{
    AclSandbox, AclSandboxChild, AclSandboxChildResult, AclSandboxOptions, AclSandboxSpawnOptions,
    AclStdio, TempDirOption,
};
pub use skill::{
    ACL_DIAGNOSIS_SKILL, ACL_SKILL_PROVIDER, AclDiagnosisSkillProvider, ExtractedAclSkill,
    ParsedSkill, extract_acl_skill_resources, parse_skill, register_acl_diagnosis_skill,
};
pub use spawn::{
    RestrictedProcessSpawner, RestrictedSpawnOptions, SpawnedInherited, SpawnedNative,
    build_command_line, quote_arg,
};
pub use write_grant::AclWriteGrant;
