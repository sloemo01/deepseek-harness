//! Exact patch planning, preflight simulation, and sequential commit pipeline.
//!
//! Ported from `packages/fs/tool-fs/src/patch/{types,plan,preflight,execute,index}.ts`.
//! The oracle's Cordis context, waterfall, filesystem-provider, and sandbox
//! service references are represented by narrow native seams in this unit:
//! `PatchObservationPolicy`, `PatchMutationProvider`, and `SandboxErrorMapper`.
//! They exist because the core Rust fs/sandbox service lanes do not yet expose
//! the complete cross-process contract; integrators should bridge those lanes
//! to these traits rather than duplicate patch behavior.

pub mod execute;
pub mod plan;
pub mod preflight;
pub mod provider;
pub mod types;

pub use execute::commit_patch;
pub use plan::{
    FsSandboxController, NoObservationPolicy, PatchObservationPolicy, SandboxErrorMapper,
    SourceIntentKind, destination_intent, escalation_hint_marker, mutation_targets, patch_failure,
    plan_patch, remediate_patch_error, sandbox_denial_marker, source_intent,
};
pub use preflight::preflight_patch;
pub use provider::{
    DeleteOutcome, DestinationGuard, FS_ABORTED, FS_PATCH_MISMATCH, FS_SAME_TARGET,
    LocalPatchProvider, MoveOutcome, PATCH_SYMLINK_SOURCE, PATCH_SYNTAX, PatchError,
    PatchMutationProvider, SourceGuard, throw_if_aborted,
};
pub use types::{
    PatchExecution, PatchExecutionReport, PatchExecutionRequest, PatchFailure, PatchFailureCode,
    PatchFileChange, PatchOperationKind, PatchOperationOutcome, PatchOperationRecord, PatchPlan,
    PatchRefusal, PlannedOperation, PlannedOperationKind, SandboxExecutionPolicy,
};

use dsh_fs_fs::FileSystem;

/// Preflight a whole patch before sequential guarded mutations; business
/// failures become records.
pub fn execute_patch(
    fs: &dyn FileSystem,
    provider: &dyn PatchMutationProvider,
    observations: &dyn PatchObservationPolicy,
    sandbox: &dyn SandboxErrorMapper,
    exec: &PatchExecution,
    request: &PatchExecutionRequest,
) -> PatchExecutionReport {
    let plan = match plan_patch(fs, sandbox, exec, request) {
        Ok(plan) => plan,
        Err(error) => {
            return PatchExecutionReport::Syntax {
                failure: PatchFailure {
                    code: PATCH_SYNTAX.into(),
                    message: error.to_string(),
                    hunk_line: None,
                },
            };
        }
    };
    let mut refusals = plan.refusals.clone();
    refusals.extend(preflight_patch(
        fs,
        observations,
        sandbox,
        exec,
        request.sandbox_policy.as_ref(),
        &plan.operations,
    ));
    refusals.sort_by_key(|refusal| refusal.operation.index);
    if !refusals.is_empty() {
        return PatchExecutionReport::Preflight { refusals };
    }
    commit_patch(
        fs,
        provider,
        observations,
        sandbox,
        exec,
        request.sandbox_policy.as_ref(),
        &plan.operations,
    )
}

#[cfg(test)]
mod tests;
