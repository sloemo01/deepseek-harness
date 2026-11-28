//! Read-only simulation of patch effects; internal reads never establish model
//! observation.

use crate::units::u107a::{ApplyHunksResult, apply_hunks};
use dsh_fs_fs::{EntryKind, FileSystem, FsInfo, FsTarget, normalize_line_endings};
use std::collections::HashMap;
use std::path::PathBuf;

use super::plan::{
    PatchObservationPolicy, SandboxErrorMapper, SourceIntentKind, destination_intent,
    patch_failure, source_intent,
};
use super::provider::{
    DestinationGuard, FS_PATCH_MISMATCH, FS_SAME_TARGET, PATCH_SYMLINK_SOURCE, PatchError,
};
use super::types::{
    PatchExecution, PatchFailure, PatchRefusal, PlannedOperation, PlannedOperationKind,
    SandboxExecutionPolicy,
};

#[derive(Clone)]
struct SimulatedFile {
    exists: bool,
    info: Option<FsInfo>,
    content: Option<String>,
    touched: bool,
}

struct Preflight<'a> {
    fs: &'a dyn FileSystem,
    observations: &'a dyn PatchObservationPolicy,
    exec: &'a PatchExecution,
    sandbox: &'a dyn SandboxErrorMapper,
    policy: Option<&'a SandboxExecutionPolicy>,
    failure_path: String,
    states: HashMap<PathBuf, SimulatedFile>,
}

impl Preflight<'_> {
    fn state(&mut self, target: &FsTarget) -> Result<SimulatedFile, PatchError> {
        if let Some(known) = self.states.get(&target.key) {
            return Ok(known.clone());
        }
        let info = self.fs.stat(target).map_err(PatchError::from)?;
        let state = SimulatedFile {
            exists: info.is_some(),
            info,
            content: None,
            touched: false,
        };
        self.states.insert(target.key.clone(), state.clone());
        Ok(state)
    }

    fn regular(&self, state: &SimulatedFile, target: &FsTarget) -> Result<(), PatchError> {
        if state
            .info
            .as_ref()
            .is_some_and(|info| info.kind != EntryKind::File)
        {
            return Err(PatchError::new(
                "FS_NOT_REGULAR_FILE",
                format!(
                    "cannot modify \"{}\": not a regular file",
                    target.display_path.display()
                ),
            ));
        }
        Ok(())
    }

    fn source(
        &mut self,
        state: &SimulatedFile,
        target: &FsTarget,
        kind: &'static str,
    ) -> Result<(), PatchError> {
        let intent = if state.touched {
            None
        } else {
            source_intent(
                self.observations,
                target,
                if kind == "delete" {
                    SourceIntentKind::Delete
                } else {
                    SourceIntentKind::Edit
                },
            )?
        };
        if !state.exists {
            return Err(PatchError::new(
                "FS_NOT_FOUND",
                format!(
                    "cannot {kind} \"{}\": not found",
                    target.display_path.display()
                ),
            ));
        }
        self.regular(state, target)?;
        if intent.is_some_and(|intent| {
            Some(intent.version) != state.info.as_ref().map(|info| info.version.clone())
        }) {
            return Err(PatchError::new(
                "FS_STALE_VERSION",
                format!(
                    "cannot {kind} \"{}\": file changed since it was read",
                    target.display_path.display()
                ),
            ));
        }
        Ok(())
    }

    fn destination(&mut self, state: &SimulatedFile, target: &FsTarget) -> Result<(), PatchError> {
        let intent = if state.touched {
            None
        } else {
            destination_intent(self.observations, target)
        };
        self.regular(state, target)?;
        if matches!(intent, Some(DestinationGuard::CreateIfAbsent)) && state.exists {
            return Err(PatchError::new(
                "FS_NOT_OBSERVED",
                format!(
                    "cannot overwrite existing \"{}\" without reading it first",
                    target.display_path.display()
                ),
            ));
        }
        if let Some(DestinationGuard::ReplaceIfVersion(version)) = intent {
            if !state.exists || state.info.as_ref().map(|info| &info.version) != Some(&version) {
                return Err(PatchError::new(
                    "FS_STALE_VERSION",
                    format!(
                        "cannot write \"{}\": file changed since it was read",
                        target.display_path.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    fn content(&mut self, target: &FsTarget) -> Result<String, PatchError> {
        if let Some(content) = self
            .states
            .get(&target.key)
            .and_then(|state| state.content.clone())
        {
            return Ok(content);
        }
        let text = self.fs.read_text(target).map_err(PatchError::from)?;
        // readText samples only a prefix for NUL bytes; the mutation path rejects any NUL.
        if text.contains('\0') {
            return Err(PatchError::new(
                "FS_NOT_TEXT",
                format!(
                    "cannot patch \"{}\": binary file",
                    target.display_path.display()
                ),
            ));
        }
        let content = normalize_line_endings(&text);
        if let Some(state) = self.states.get_mut(&target.key) {
            state.content = Some(content.clone());
        }
        Ok(content)
    }

    fn publish(&mut self, target: &FsTarget, content: Option<String>) {
        self.states.insert(
            target.key.clone(),
            SimulatedFile {
                exists: content.is_some(),
                info: None,
                content,
                touched: true,
            },
        );
    }

    /// Simulate one operation; a filesystem refusal becomes the operation's failure.
    fn check(&mut self, operation: &PlannedOperation) -> Option<PatchFailure> {
        self.failure_path = operation.target.display_path.display().to_string();
        match self.simulate(operation) {
            Ok(failure) => failure,
            Err(error) => Some(patch_failure(
                self.sandbox,
                self.policy,
                error,
                &self.failure_path,
            )),
        }
    }

    fn simulate(
        &mut self,
        operation: &PlannedOperation,
    ) -> Result<Option<PatchFailure>, PatchError> {
        if let PlannedOperationKind::Move { destination, .. } = &operation.kind {
            if operation.target.key == destination.key {
                return Err(PatchError::new(
                    FS_SAME_TARGET,
                    format!(
                        "cannot move \"{}\" to itself",
                        operation.target.display_path.display()
                    ),
                ));
            }
        }
        if matches!(
            operation.kind,
            PlannedOperationKind::Delete | PlannedOperationKind::Move { .. }
        ) {
            let info = self
                .fs
                .lstat(&self.exec.input_path(&operation.raw_path))
                .map_err(PatchError::from)?;
            if info.is_some_and(|info| info.kind == EntryKind::Symlink) {
                let verb = if matches!(operation.kind, PlannedOperationKind::Delete) {
                    "delete"
                } else {
                    "move"
                };
                return Ok(Some(PatchFailure {
                    code: PATCH_SYMLINK_SOURCE.into(),
                    message: format!(
                        "cannot {verb} \"{}\": path is a symbolic link — operate on its target path instead",
                        operation.target.display_path.display()
                    ),
                    hunk_line: None,
                }));
            }
        }
        let state = self.state(&operation.target)?;
        match &operation.kind {
            PlannedOperationKind::Add { content } => {
                self.destination(&state, &operation.target)?;
                self.publish(&operation.target, Some(content.clone()));
                Ok(None)
            }
            PlannedOperationKind::Delete => {
                self.source(&state, &operation.target, "delete")?;
                self.publish(&operation.target, None);
                Ok(None)
            }
            PlannedOperationKind::Update { hunks } => {
                self.source(&state, &operation.target, "edit")?;
                let content = self.content(&operation.target)?;
                self.apply_and_publish(operation, &operation.target, hunks, &content, None)
            }
            PlannedOperationKind::Move { destination, hunks } => {
                self.source(&state, &operation.target, "move")?;
                self.failure_path = destination.display_path.display().to_string();
                let destination_state = self.state(destination)?;
                self.destination(&destination_state, destination)?;
                self.failure_path = operation.target.display_path.display().to_string();
                let content = self.content(&operation.target)?;
                self.apply_and_publish(
                    operation,
                    &operation.target,
                    hunks,
                    &content,
                    Some(destination),
                )
            }
        }
    }

    fn apply_and_publish(
        &mut self,
        operation: &PlannedOperation,
        target: &FsTarget,
        hunks: &[crate::units::u107a::PatchHunk],
        content: &str,
        move_destination: Option<&FsTarget>,
    ) -> Result<Option<PatchFailure>, PatchError> {
        let result = apply_hunks(content, hunks);
        let ApplyHunksResult::Ok { after } = result else {
            let ApplyHunksResult::Failed { failure } = result else {
                unreachable!()
            };
            let first = failure.pattern.first().cloned().unwrap_or_default();
            let character_count = first.chars().count();
            let preview: String = first.chars().take(80).collect();
            let preview = if character_count > 80 {
                format!("{preview}…")
            } else {
                preview
            };
            return Ok(Some(PatchFailure {
                code: FS_PATCH_MISMATCH.into(),
                message: format!(
                    "cannot patch \"{}\": hunk at patch line {} ({}) does not match — {preview}",
                    operation.target.display_path.display(),
                    failure.hunk_line_number,
                    failure.stage
                ),
                hunk_line: Some(failure.hunk_line_number),
            }));
        };
        if let Some(destination) = move_destination {
            self.publish(destination, Some(after));
            self.publish(target, None);
        } else {
            self.publish(target, Some(after));
        }
        Ok(None)
    }
}

/// Collect every independent preflight refusal while simulating only admitted
/// operations. Any refusal forbids the commit phase.
pub fn preflight_patch(
    fs: &dyn FileSystem,
    observations: &dyn PatchObservationPolicy,
    sandbox: &dyn SandboxErrorMapper,
    exec: &PatchExecution,
    policy: Option<&SandboxExecutionPolicy>,
    operations: &[PlannedOperation],
) -> Vec<PatchRefusal> {
    let mut preflight = Preflight {
        fs,
        observations,
        exec,
        sandbox,
        policy,
        failure_path: String::new(),
        states: HashMap::new(),
    };
    let mut refusals = Vec::new();
    for operation in operations {
        if let Some(failure) = preflight.check(operation) {
            refusals.push(PatchRefusal {
                operation: operation.record.clone(),
                failure,
            });
        }
    }
    refusals
}
