//! Sequential provider commits with truthful partial results and uncertainty
//! checks.

use dsh_fs_fs::{FileSystem, FsInfo, FsTarget};

use super::plan::{
    PatchObservationPolicy, SandboxErrorMapper, SourceIntentKind, destination_intent,
    mutation_targets, patch_failure, source_intent,
};
use super::provider::{FS_ABORTED, PatchError, PatchMutationProvider};
use super::types::{
    PatchExecution, PatchExecutionReport, PatchFailure, PatchFileChange, PatchOperationOutcome,
    PlannedOperation, PlannedOperationKind, SandboxExecutionPolicy,
};

struct BeforeTarget {
    target: FsTarget,
    info: Option<FsInfo>,
}

/// An aborted tool signal must not cancel this independent outcome check.
fn unchanged(fs: &dyn FileSystem, before: &[BeforeTarget]) -> bool {
    for entry in before {
        let Ok(after) = fs.stat(&entry.target) else {
            return false;
        };
        if after.map(|info| info.version) != entry.info.as_ref().map(|info| info.version.clone()) {
            return false;
        }
    }
    true
}

fn process_path(target: &FsTarget) -> String {
    target.key.display().to_string()
}

fn skipped(operation: &PlannedOperation) -> PatchOperationOutcome {
    PatchOperationOutcome::Skipped {
        operation: operation.record.clone(),
    }
}

fn push_affected(paths: &mut Vec<String>, path: String) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

/// Commit a fully admitted plan; the first failure stops later operations
/// without rollback.
pub fn commit_patch(
    fs: &dyn FileSystem,
    provider: &dyn PatchMutationProvider,
    observations: &dyn PatchObservationPolicy,
    sandbox: &dyn SandboxErrorMapper,
    exec: &PatchExecution,
    policy: Option<&SandboxExecutionPolicy>,
    operations: &[PlannedOperation],
) -> PatchExecutionReport {
    let mut outcomes: Vec<PatchOperationOutcome> = operations.iter().map(skipped).collect();
    let mut affected_paths = Vec::new();
    let mut cancelled = false;

    for (index, operation) in operations.iter().enumerate() {
        if exec.aborted() {
            cancelled = true;
            break;
        }
        let mut started = false;
        let mut before: Vec<BeforeTarget> = Vec::new();
        let mut failure_path = operation.target.display_path.display().to_string();
        let record = operation.record.clone();
        let outcome: PatchOperationOutcome;

        let attempt: Result<PatchOperationOutcome, PatchError> = (|| {
            before = mutation_targets(operation)
                .into_iter()
                .map(|target| {
                    fs.stat(&target)
                        .map(|info| BeforeTarget { target, info })
                        .map_err(PatchError::from)
                })
                .collect::<Result<Vec<_>, _>>()?;
            match &operation.kind {
                PlannedOperationKind::Add { content } => {
                    let intent = destination_intent(observations, &operation.target);
                    started = true;
                    let result = provider.write_text(
                        &operation.target,
                        content,
                        intent.as_ref(),
                        &exec.cancellation,
                        policy,
                    )?;
                    observations.observe_present(&operation.target, result.version.clone());
                    let path = process_path(&operation.target);
                    push_affected(&mut affected_paths, path.clone());
                    Ok(PatchOperationOutcome::Completed {
                        operation: record.clone(),
                        changes: vec![PatchFileChange {
                            path,
                            before: result.before,
                            after: Some(result.after),
                        }],
                    })
                }
                PlannedOperationKind::Update { hunks } => {
                    let intent =
                        source_intent(observations, &operation.target, SourceIntentKind::Edit)?;
                    started = true;
                    let result = provider.patch_text(
                        &operation.target,
                        hunks,
                        intent.as_ref(),
                        &exec.cancellation,
                        policy,
                    )?;
                    observations.observe_present(&operation.target, result.version.clone());
                    let path = process_path(&operation.target);
                    push_affected(&mut affected_paths, path.clone());
                    Ok(PatchOperationOutcome::Completed {
                        operation: record.clone(),
                        changes: vec![PatchFileChange {
                            path,
                            before: Some(result.before),
                            after: Some(result.after),
                        }],
                    })
                }
                PlannedOperationKind::Delete => {
                    let intent =
                        source_intent(observations, &operation.target, SourceIntentKind::Delete)?;
                    started = true;
                    let result = provider.delete_file(
                        &operation.target,
                        intent.as_ref(),
                        &exec.cancellation,
                        policy,
                    )?;
                    observations.observe_absent(&operation.target);
                    let path = process_path(&operation.target);
                    push_affected(&mut affected_paths, path.clone());
                    Ok(PatchOperationOutcome::Completed {
                        operation: record.clone(),
                        changes: vec![PatchFileChange {
                            path,
                            before: result.before,
                            after: None,
                        }],
                    })
                }
                PlannedOperationKind::Move { destination, hunks } => {
                    let expected_source =
                        source_intent(observations, &operation.target, SourceIntentKind::Edit)?;
                    failure_path = destination.display_path.display().to_string();
                    let expected_destination = destination_intent(observations, destination);
                    started = true;
                    let result = provider.move_file(
                        &operation.target,
                        destination,
                        hunks,
                        expected_source.as_ref(),
                        expected_destination.as_ref(),
                        &exec.cancellation,
                        policy,
                    )?;
                    let destination_path = process_path(destination);
                    push_affected(&mut affected_paths, destination_path.clone());
                    let changes = vec![PatchFileChange {
                        path: destination_path,
                        before: result.destination.before.clone(),
                        after: Some(result.destination.after.clone()),
                    }];
                    observations.observe_present(destination, result.destination.version.clone());
                    if result.source_deleted {
                        observations.observe_absent(&operation.target);
                        let source_path = process_path(&operation.target);
                        push_affected(&mut affected_paths, source_path.clone());
                        let mut all_changes = changes;
                        all_changes.push(PatchFileChange {
                            path: source_path,
                            before: result.source_before,
                            after: None,
                        });
                        Ok(PatchOperationOutcome::Completed {
                            operation: record.clone(),
                            changes: all_changes,
                        })
                    } else {
                        let source_failure = result.source_failure.ok_or_else(|| {
                            PatchError::new(
                                "FS_IO_ERROR",
                                "move provider reported a retained source without its failure",
                            )
                        })?;
                        Ok(PatchOperationOutcome::Failed {
                            operation: record.clone(),
                            failure: patch_failure(
                                sandbox,
                                policy,
                                source_failure,
                                &operation.target.display_path.display().to_string(),
                            ),
                            changes,
                        })
                    }
                }
            }
        })();

        match attempt {
            Ok(value) => outcome = value,
            Err(error) => {
                let failure = patch_failure(sandbox, policy, error.clone(), &failure_path);
                // A cancelled remote request rejects while the provider may still be writing;
                // an I/O failure is settled by unchanged versions.
                let uncertain = started
                    && (error.code == FS_ABORTED
                        || (error.code == "FS_IO_ERROR" && !unchanged(fs, &before)));
                outcome = if uncertain {
                    PatchOperationOutcome::Unknown {
                        operation: record.clone(),
                        failure: PatchFailure {
                            code: failure.code,
                            message: format!(
                                "{} — re-read the affected files before retrying",
                                failure.message
                            ),
                            hunk_line: failure.hunk_line,
                        },
                    }
                } else {
                    PatchOperationOutcome::Failed {
                        operation: record.clone(),
                        failure,
                        changes: Vec::new(),
                    }
                };
            }
        }

        let completed = matches!(outcome, PatchOperationOutcome::Completed { .. });
        outcomes[index] = outcome;
        if !completed {
            cancelled = exec.aborted();
            break;
        }
    }

    PatchExecutionReport::Commit {
        outcomes,
        affected_paths,
        cancelled,
    }
}
