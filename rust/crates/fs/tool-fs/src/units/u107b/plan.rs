//! Patch parsing, target identity, observation intents, and diagnostic policy.

use crate::units::u107a::patch::PatchParseError;
use crate::units::u107a::{ObservationPolicy, PatchOperation, parse_patch};
use dsh_fs_fs::{FileSystem, FsTarget, FsVersion};
use dsh_fs_fs_observation_policy::units::u112a::WriteGuard;
use std::collections::HashMap;
use std::path::PathBuf;

use super::provider::{DestinationGuard, PatchError, SourceGuard, throw_if_aborted};
use super::types::{
    PatchExecution, PatchExecutionRequest, PatchFailure, PatchOperationKind, PatchOperationRecord,
    PatchPlan, PlannedOperation, PlannedOperationKind, SandboxExecutionPolicy,
};

/// Observation-guard seam replacing the TypeScript `fs/write-intent`,
/// `fs/edit-intent`, `fs/delete-intent`, and `fs/observed` Cordis events while
/// the native event waterfall is integrated. Implementations must preserve the
/// oracle's single-slot decision semantics.
pub trait PatchObservationPolicy: Send + Sync {
    fn write_intent(&self, target: &FsTarget) -> Option<DestinationGuard>;
    fn edit_intent(&self, target: &FsTarget) -> Result<Option<SourceGuard>, PatchError>;
    fn delete_intent(&self, target: &FsTarget) -> Result<Option<SourceGuard>, PatchError>;
    fn observe_present(&self, target: &FsTarget, version: FsVersion);
    fn observe_absent(&self, target: &FsTarget);
}

/// Disabled observation policy: bare providers mutate unconditionally.
pub struct NoObservationPolicy;

impl PatchObservationPolicy for NoObservationPolicy {
    fn write_intent(&self, _target: &FsTarget) -> Option<DestinationGuard> {
        None
    }
    fn edit_intent(&self, _target: &FsTarget) -> Result<Option<SourceGuard>, PatchError> {
        Ok(None)
    }
    fn delete_intent(&self, _target: &FsTarget) -> Result<Option<SourceGuard>, PatchError> {
        Ok(None)
    }
    fn observe_present(&self, _target: &FsTarget, _version: FsVersion) {}
    fn observe_absent(&self, _target: &FsTarget) {}
}

fn convert_write_guard(guard: WriteGuard) -> DestinationGuard {
    match guard {
        WriteGuard::CreateIfAbsent => DestinationGuard::CreateIfAbsent,
        WriteGuard::ReplaceIfVersion(version) => DestinationGuard::ReplaceIfVersion(version),
    }
}

impl PatchObservationPolicy for ObservationPolicy {
    fn write_intent(&self, target: &FsTarget) -> Option<DestinationGuard> {
        match self {
            ObservationPolicy::Disabled => None,
            ObservationPolicy::Agentless => Some(DestinationGuard::CreateIfAbsent),
            ObservationPolicy::Session(observations) => {
                Some(convert_write_guard(observations.write_intent(target)))
            }
        }
    }

    fn edit_intent(&self, target: &FsTarget) -> Result<Option<SourceGuard>, PatchError> {
        match self {
            ObservationPolicy::Disabled => Ok(None),
            ObservationPolicy::Agentless => Err(PatchError::new(
                "FS_NOT_OBSERVED",
                format!(
                    "edit requires reading \"{}\" first",
                    target.display_path.display()
                ),
            )),
            ObservationPolicy::Session(observations) => observations
                .edit_intent(target)
                .map(|version| Some(SourceGuard { version }))
                .map_err(PatchError::from),
        }
    }

    fn delete_intent(&self, target: &FsTarget) -> Result<Option<SourceGuard>, PatchError> {
        match self {
            ObservationPolicy::Disabled => Ok(None),
            ObservationPolicy::Agentless => Err(PatchError::new(
                "FS_NOT_OBSERVED",
                format!(
                    "delete requires reading \"{}\" first",
                    target.display_path.display()
                ),
            )),
            ObservationPolicy::Session(observations) => observations
                .delete_intent(target)
                .map(|version| Some(SourceGuard { version }))
                .map_err(PatchError::from),
        }
    }

    fn observe_present(&self, target: &FsTarget, version: FsVersion) {
        if let ObservationPolicy::Session(observations) = self {
            observations.observe(target, Some(version));
        }
    }

    fn observe_absent(&self, target: &FsTarget) {
        if let ObservationPolicy::Session(observations) = self {
            observations.observe(target, None);
        }
    }
}

pub fn sandbox_denial_marker(mode: &str) -> String {
    format!("[sandbox: file access denied under {mode} mode]")
}

pub fn escalation_hint_marker(subject: &str) -> String {
    format!(
        "[sandbox escalation available: retry this exact {subject} once with sandbox_permissions set to a wider mode and a justification if the user approves]"
    )
}

/// Denial mapper seam mirroring `FsSandboxController.mapError`. Construction
/// and escalation approval remain owned by the sandbox/tool-integration lane.
pub trait SandboxErrorMapper: Send + Sync {
    fn map_error(&self, error: PatchError, policy: Option<&SandboxExecutionPolicy>) -> PatchError;
}

/// Default mapper for the mounted-filesystem composition. Policy resolution
/// itself is deliberately outside this unit; commit receives the already
/// resolved policy in `PatchExecutionRequest`, exactly as in the oracle.
pub struct FsSandboxController;

impl SandboxErrorMapper for FsSandboxController {
    fn map_error(&self, error: PatchError, policy: Option<&SandboxExecutionPolicy>) -> PatchError {
        if error.code != "FS_SANDBOX_DENIED" {
            return error;
        }
        let Some(policy) = policy else {
            return error;
        };
        PatchError::new(
            "FS_SANDBOX_DENIED",
            format!(
                "{}\n{}",
                sandbox_denial_marker(&policy.mode),
                escalation_hint_marker("operation")
            ),
        )
    }
}

/// Apply the stable model-facing remediation for guarded mutation failures.
pub fn remediate_patch_error(error: PatchError, display_path: &str) -> PatchError {
    match error.code.as_str() {
        "FS_NOT_OBSERVED" => PatchError::new(
            error.code,
            format!(
                "cannot modify \"{display_path}\": file has not been read — read the file, then retry"
            ),
        ),
        "FS_STALE_VERSION" => PatchError::new(
            error.code,
            format!("{} — re-read the file, then retry", error.message),
        ),
        _ => error,
    }
}

/// Source guard without recording an observation.
pub fn source_intent(
    observations: &dyn PatchObservationPolicy,
    target: &FsTarget,
    kind: SourceIntentKind,
) -> Result<Option<SourceGuard>, PatchError> {
    match kind {
        SourceIntentKind::Delete => observations.delete_intent(target),
        SourceIntentKind::Edit => observations.edit_intent(target),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceIntentKind {
    Delete,
    Edit,
}

/// Write guard without recording an observation.
pub fn destination_intent(
    observations: &dyn PatchObservationPolicy,
    target: &FsTarget,
) -> Option<DestinationGuard> {
    observations.write_intent(target)
}

/// Preserve filesystem codes while applying model-facing error policy.
pub fn patch_failure(
    sandbox: &dyn SandboxErrorMapper,
    policy: Option<&SandboxExecutionPolicy>,
    error: PatchError,
    path: &str,
) -> PatchFailure {
    let mapped = remediate_patch_error(sandbox.map_error(error, policy), path);
    PatchFailure {
        code: mapped.code,
        message: mapped.message,
        hunk_line: None,
    }
}

/// List all targets the operation can mutate, with destination first for a
/// move.
pub fn mutation_targets(operation: &PlannedOperation) -> Vec<FsTarget> {
    match &operation.kind {
        PlannedOperationKind::Move { destination, .. } => {
            vec![destination.clone(), operation.target.clone()]
        }
        _ => vec![operation.target.clone()],
    }
}

fn resolve_path(
    fs: &dyn FileSystem,
    exec: &PatchExecution,
    spelling: &str,
    targets: &mut HashMap<PathBuf, FsTarget>,
) -> Result<FsTarget, PatchError> {
    throw_if_aborted(&exec.cancellation, "resolve")?;
    let target = fs
        .resolve(&exec.input_path(spelling))
        .map_err(PatchError::from)?;
    throw_if_aborted(&exec.cancellation, "resolve")?;
    if let Some(prior) = targets.get(&target.key) {
        return Ok(prior.clone());
    }
    targets.insert(target.key.clone(), target.clone());
    Ok(target)
}

/// Resolve every operation without dropping repeated aliases or splitting
/// moves. Targets are shared by canonical key, exactly as the TypeScript plan.
pub fn plan_patch(
    fs: &dyn FileSystem,
    sandbox: &dyn SandboxErrorMapper,
    exec: &PatchExecution,
    request: &PatchExecutionRequest,
) -> Result<PatchPlan, PatchParseError> {
    let parsed = parse_patch(&request.patch)?;
    let mut targets = HashMap::new();
    let mut result = PatchPlan {
        operations: Vec::new(),
        refusals: Vec::new(),
    };

    for (index, operation) in parsed.iter().cloned().enumerate() {
        let (source_spelling, patch_line, move_to) = match &operation {
            PatchOperation::Add {
                path, line_number, ..
            }
            | PatchOperation::Delete {
                path, line_number, ..
            } => (path.clone(), *line_number, None),
            PatchOperation::Update {
                path,
                line_number,
                move_to,
                ..
            } => (path.clone(), *line_number, move_to.clone()),
        };
        let kind = if move_to.is_some() {
            PatchOperationKind::Move
        } else {
            match operation {
                PatchOperation::Add { .. } => PatchOperationKind::Add,
                PatchOperation::Delete { .. } => PatchOperationKind::Delete,
                PatchOperation::Update { .. } => PatchOperationKind::Update,
            }
        };
        let mut record = PatchOperationRecord {
            index,
            kind,
            path: source_spelling.clone(),
            destination: move_to.clone(),
            patch_line,
        };
        let mut failure_path = source_spelling.clone();
        let target = match resolve_path(fs, exec, &source_spelling, &mut targets) {
            Ok(target) => target,
            Err(error) => {
                result.refusals.push(super::types::PatchRefusal {
                    operation: record,
                    failure: patch_failure(
                        sandbox,
                        request.sandbox_policy.as_ref(),
                        error,
                        &failure_path,
                    ),
                });
                continue;
            }
        };
        record.path = target.display_path.display().to_string();
        match operation {
            PatchOperation::Add { content, .. } => result.operations.push(PlannedOperation {
                record,
                target,
                raw_path: source_spelling,
                kind: PlannedOperationKind::Add { content },
            }),
            PatchOperation::Delete { .. } => result.operations.push(PlannedOperation {
                record,
                target,
                raw_path: source_spelling,
                kind: PlannedOperationKind::Delete,
            }),
            PatchOperation::Update { hunks, move_to, .. } => {
                if let Some(destination_spelling) = move_to {
                    failure_path = destination_spelling.clone();
                    match resolve_path(fs, exec, &destination_spelling, &mut targets) {
                        Ok(destination) => {
                            record.destination =
                                Some(destination.display_path.display().to_string());
                            result.operations.push(PlannedOperation {
                                record,
                                target,
                                raw_path: source_spelling,
                                kind: PlannedOperationKind::Move { destination, hunks },
                            });
                        }
                        Err(error) => {
                            result.refusals.push(super::types::PatchRefusal {
                                operation: record,
                                failure: patch_failure(
                                    sandbox,
                                    request.sandbox_policy.as_ref(),
                                    error,
                                    &failure_path,
                                ),
                            });
                        }
                    }
                } else {
                    result.operations.push(PlannedOperation {
                        record,
                        target,
                        raw_path: source_spelling,
                        kind: PlannedOperationKind::Update { hunks },
                    });
                }
            }
        }
    }
    Ok(result)
}
