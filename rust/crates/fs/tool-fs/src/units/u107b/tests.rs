use super::*;
use crate::units::u107a::{ApplyHunksResult, ObservationPolicy, apply_hunks};
use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use dsh_fs_fs::{EditOutcome, FileSystem, FsTarget, WriteOutcome};
use dsh_fs_fs_local::LocalFileSystem;
use dsh_fs_fs_observation_policy::units::u112a::Observations;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn patch(operations: &[&str]) -> String {
    let mut lines = vec!["*** Begin Patch".to_owned()];
    lines.extend(operations.iter().map(|operation| operation.to_string()));
    lines.push("*** End Patch".to_owned());
    lines.join("\n")
}
fn add(path: &str, content: &str) -> String {
    format!("*** Add File: {path}\n+{content}")
}
fn update(path: &str, before: &str, after: &str) -> String {
    format!("*** Update File: {path}\n@@\n-{before}\n+{after}")
}
fn delete(path: &str) -> String {
    format!("*** Delete File: {path}")
}
fn move_op(source: &str, destination: &str, before: &str, after: &str) -> String {
    format!("*** Update File: {source}\n*** Move to: {destination}\n@@\n-{before}\n+{after}")
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    fs: LocalFileSystem,
    observations: Arc<Observations>,
    exec: PatchExecution,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let fs = LocalFileSystem::new(&root, 4 * 1024 * 1024).unwrap();
        let exec = PatchExecution::new(root.clone());
        Self {
            _dir: dir,
            root,
            fs,
            observations: Arc::new(Observations::default()),
            exec,
        }
    }
    fn target(&self, name: &str) -> FsTarget {
        self.fs.resolve(Path::new(name)).unwrap()
    }
    fn file(&self, name: &str, content: &str) -> FsTarget {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
        let target = self.target(name);
        let info = self.fs.stat(&target).unwrap().unwrap();
        self.observations.observe(&target, Some(info.version));
        target
    }
    fn bytes(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(name)).unwrap()
    }
    fn policy(&self) -> ObservationPolicy {
        ObservationPolicy::Session(self.observations.clone())
    }
    fn run(&self, text: &str) -> PatchExecutionReport {
        let provider = LocalPatchProvider::new(&self.fs);
        execute_patch(
            &self.fs,
            &provider,
            &self.policy(),
            &FsSandboxController,
            &self.exec,
            &PatchExecutionRequest {
                patch: text.to_owned(),
                sandbox_policy: None,
            },
        )
    }
    fn run_with_provider(
        &self,
        provider: &dyn PatchMutationProvider,
        text: &str,
    ) -> PatchExecutionReport {
        execute_patch(
            &self.fs,
            provider,
            &self.policy(),
            &FsSandboxController,
            &self.exec,
            &PatchExecutionRequest {
                patch: text.to_owned(),
                sandbox_policy: None,
            },
        )
    }
}

fn commit(report: PatchExecutionReport) -> (Vec<PatchOperationOutcome>, Vec<String>, bool) {
    let PatchExecutionReport::Commit {
        outcomes,
        affected_paths,
        cancelled,
    } = report
    else {
        panic!("expected commit report: {report:?}")
    };
    (outcomes, affected_paths, cancelled)
}

#[test]
fn commits_multiple_operations_with_exact_report_shape_and_crlf_storage() {
    let fixture = Fixture::new();
    fixture.file("a", "old\r\ntail\r\n");
    let text = patch(&[
        "*** Update File: a\n@@\n-old\n+new\n@@\n-tail\n+end",
        &add("b", "new"),
    ]);
    let (outcomes, affected, cancelled) = commit(fixture.run(&text));
    assert!(!cancelled);
    assert_eq!(outcomes.len(), 2);
    assert!(
        outcomes
            .iter()
            .all(|outcome| outcome.status() == "completed")
    );
    assert_eq!(outcomes[0].operation().kind, PatchOperationKind::Update);
    assert_eq!(outcomes[0].operation().patch_line, 2);
    assert_eq!(outcomes[1].operation().kind, PatchOperationKind::Add);
    assert_eq!(outcomes[1].operation().patch_line, 9);
    let first_changes = outcomes[0].changes().unwrap();
    assert_eq!(first_changes[0].before.as_deref(), Some("old\ntail\n"));
    assert_eq!(first_changes[0].after.as_deref(), Some("new\nend\n"));
    assert_eq!(
        affected,
        vec![
            first_changes[0].path.clone(),
            outcomes[1].changes().unwrap()[0].path.clone()
        ]
    );
    assert_eq!(fixture.bytes("a"), "new\r\nend\r\n");
    assert_eq!(fixture.bytes("b"), "new\n");
    let a_info = fixture.fs.stat(&fixture.target("a")).unwrap().unwrap();
    assert_eq!(
        fixture
            .observations
            .edit_intent(&fixture.target("a"))
            .unwrap(),
        a_info.version
    );
}

#[test]
fn simulates_create_update_delete_recreate_and_reacquires_versions() {
    let fixture = Fixture::new();
    let text = patch(&[
        &add("a", "new"),
        &update("a", "new", "last"),
        &delete("a"),
        &add("a", "final"),
    ]);
    let (outcomes, affected, _) = commit(fixture.run(&text));
    assert_eq!(outcomes.len(), 4);
    assert!(
        outcomes
            .iter()
            .all(|outcome| outcome.status() == "completed")
    );
    assert_eq!(fixture.bytes("a"), "final\n");
    assert_eq!(
        affected,
        vec![fixture.target("a").key.display().to_string()]
    );
    let final_version = fixture
        .fs
        .stat(&fixture.target("a"))
        .unwrap()
        .unwrap()
        .version;
    assert_eq!(
        fixture
            .observations
            .edit_intent(&fixture.target("a"))
            .unwrap(),
        final_version
    );
}

#[test]
fn move_publishes_destination_then_updates_it_in_the_same_patch() {
    let fixture = Fixture::new();
    fixture.file("a", "old\r\n");
    fixture.file("b", "previous\n");
    let text = patch(&[
        &move_op("a", "b", "old", "new"),
        &update("b", "new", "last"),
    ]);
    let (outcomes, affected, _) = commit(fixture.run(&text));
    assert_eq!(outcomes.len(), 2);
    assert!(
        outcomes
            .iter()
            .all(|outcome| outcome.status() == "completed")
    );
    assert_eq!(outcomes[0].operation().kind, PatchOperationKind::Move);
    let move_changes = outcomes[0].changes().unwrap();
    assert_eq!(move_changes.len(), 2);
    assert_eq!(move_changes[0].before.as_deref(), Some("previous\n"));
    assert_eq!(move_changes[0].after.as_deref(), Some("new\n"));
    assert_eq!(move_changes[1].before.as_deref(), Some("old\n"));
    assert_eq!(move_changes[1].after, None);
    assert_eq!(fixture.bytes("b"), "last\r\n");
    assert!(!fixture.root.join("a").exists());
    assert_eq!(
        affected,
        vec![move_changes[0].path.clone(), move_changes[1].path.clone()]
    );
    assert_eq!(
        fixture
            .observations
            .delete_intent(&fixture.target("a"))
            .unwrap_err()
            .code,
        dsh_fs_fs::FsErrorCode::NotFound
    );
}

#[test]
fn preflight_remaps_unobserved_guards_and_prevents_every_write() {
    let fixture = Fixture::new();
    std::fs::write(fixture.root.join("a"), "old\n").unwrap();
    let text = patch(&[&update("a", "old", "new"), &add("b", "new")]);
    let report = fixture.run(&text);
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].failure.code, "FS_NOT_OBSERVED");
    let display = fixture.target("a").display_path.display().to_string();
    assert_eq!(
        refusals[0].failure.message,
        format!("cannot modify \"{display}\": file has not been read — read the file, then retry")
    );
    assert_eq!(fixture.bytes("a"), "old\n");
    assert!(!fixture.root.join("b").exists());
}

#[test]
fn resolution_refusal_keeps_raw_spelling_and_prevents_writes() {
    let fixture = Fixture::new();
    fixture.file("block", "not a directory");
    let text = patch(&[&add("block/child", "new"), &add("z", "new")]);
    let report = fixture.run(&text);
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].operation.path, "block/child");
    assert_eq!(refusals[0].operation.index, 0);
    assert_eq!(refusals[0].failure.code, "FS_NOT_FOUND");
    assert!(!fixture.root.join("z").exists());
}

#[cfg(unix)]
#[test]
fn delete_and_move_refuse_symbolic_link_sources() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    std::os::unix::fs::symlink("a", fixture.root.join("link")).unwrap();
    let text = patch(&[&delete("link"), &move_op("link", "b", "old", "new")]);
    let report = fixture.run(&text);
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 2);
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.failure.code == PATCH_SYMLINK_SOURCE)
    );
    assert!(
        refusals[0]
            .failure
            .message
            .contains("path is a symbolic link — operate on its target path instead")
    );
    assert_eq!(fixture.bytes("a"), "old\n");
    assert!(!fixture.root.join("b").exists());
}

#[test]
fn syntax_failure_has_no_hunk_line() {
    let fixture = Fixture::new();
    let report = fixture.run("not a patch");
    let PatchExecutionReport::Syntax { failure } = report else {
        panic!("expected syntax report: {report:?}")
    };
    assert_eq!(failure.code, PATCH_SYNTAX);
    assert_eq!(failure.hunk_line, None);
    assert!(
        failure
            .message
            .starts_with("Invalid patch at line 1: Expected '*** Begin Patch'")
    );
}

#[test]
fn cancellation_before_entry_produces_resolution_refusals_without_writes() {
    let fixture = Fixture::new();
    fixture.exec.cancellation.cancel();
    let text = patch(&[&add("a", "new"), &move_op("b", "c", "old", "new")]);
    let report = fixture.run(&text);
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 2);
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.failure.code == FS_ABORTED)
    );
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.failure.message == "resolve aborted")
    );
    assert!(!fixture.root.join("a").exists());
}

struct FaultingProvider<'a> {
    inner: LocalPatchProvider<'a>,
    edit_b_after_add: bool,
    io_after_external_edit: bool,
}

impl PatchMutationProvider for FaultingProvider<'_> {
    fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        intent: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<WriteOutcome, PatchError> {
        let result = self
            .inner
            .write_text(target, content, intent, cancellation, policy)?;
        if self.edit_b_after_add && target.key.ends_with("a") {
            std::fs::write(target.key.with_file_name("b"), "external edit\n").unwrap();
        }
        Ok(result)
    }
    fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[crate::units::u107a::PatchHunk],
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<EditOutcome, PatchError> {
        if self.io_after_external_edit {
            std::fs::write(&target.key, "external edit\n").unwrap();
            return Err(PatchError::new("FS_IO_ERROR", "write failed"));
        }
        self.inner
            .patch_text(target, hunks, expected, cancellation, policy)
    }
    fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<DeleteOutcome, PatchError> {
        self.inner
            .delete_file(target, expected, cancellation, policy)
    }
    fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        hunks: &[crate::units::u107a::PatchHunk],
        expected_source: Option<&SourceGuard>,
        expected_destination: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<MoveOutcome, PatchError> {
        self.inner.move_file(
            source,
            destination,
            hunks,
            expected_source,
            expected_destination,
            cancellation,
            policy,
        )
    }
}

#[test]
fn commit_retains_completed_changes_and_skips_successors_after_stale_guard() {
    let fixture = Fixture::new();
    fixture.file("b", "old\n");
    let provider = FaultingProvider {
        inner: LocalPatchProvider::new(&fixture.fs),
        edit_b_after_add: true,
        io_after_external_edit: false,
    };
    let text = patch(&[
        &add("a", "new"),
        &update("b", "old", "new"),
        &add("c", "new"),
    ]);
    let (outcomes, affected, cancelled) = commit(fixture.run_with_provider(&provider, &text));
    assert!(!cancelled);
    assert_eq!(outcomes[0].status(), "completed");
    assert_eq!(outcomes[1].status(), "failed");
    assert_eq!(outcomes[2].status(), "skipped");
    let PatchOperationOutcome::Failed {
        failure, changes, ..
    } = &outcomes[1]
    else {
        panic!("expected failed outcome")
    };
    assert_eq!(failure.code, "FS_STALE_VERSION");
    assert!(failure.message.ends_with("— re-read the file, then retry"));
    assert!(changes.is_empty());
    assert_eq!(affected.len(), 1);
    assert_eq!(fixture.bytes("a"), "new\n");
    assert_eq!(fixture.bytes("b"), "external edit\n");
    assert!(!fixture.root.join("c").exists());
}

#[test]
fn io_error_with_changed_target_is_unknown_and_carries_retry_remedy() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    let provider = FaultingProvider {
        inner: LocalPatchProvider::new(&fixture.fs),
        edit_b_after_add: false,
        io_after_external_edit: true,
    };
    let text = patch(&[&update("a", "old", "new"), &add("b", "new")]);
    let (outcomes, affected, _) = commit(fixture.run_with_provider(&provider, &text));
    assert_eq!(outcomes[0].status(), "unknown");
    assert_eq!(outcomes[1].status(), "skipped");
    let PatchOperationOutcome::Unknown { failure, .. } = &outcomes[0] else {
        panic!("expected unknown outcome")
    };
    assert_eq!(failure.code, "FS_IO_ERROR");
    assert_eq!(
        failure.message,
        "write failed — re-read the affected files before retrying"
    );
    assert!(affected.is_empty());
    assert_eq!(fixture.bytes("a"), "external edit\n");
    assert!(!fixture.root.join("b").exists());
}

struct PartialMoveProvider<'a> {
    inner: LocalPatchProvider<'a>,
}

impl PatchMutationProvider for PartialMoveProvider<'_> {
    fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        intent: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<WriteOutcome, PatchError> {
        self.inner
            .write_text(target, content, intent, cancellation, policy)
    }
    fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[crate::units::u107a::PatchHunk],
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<EditOutcome, PatchError> {
        self.inner
            .patch_text(target, hunks, expected, cancellation, policy)
    }
    fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<DeleteOutcome, PatchError> {
        self.inner
            .delete_file(target, expected, cancellation, policy)
    }
    fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        hunks: &[crate::units::u107a::PatchHunk],
        _expected_source: Option<&SourceGuard>,
        _expected_destination: Option<&DestinationGuard>,
        _cancellation: &CancellationToken,
        _policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<MoveOutcome, PatchError> {
        let before = self.inner.fs.read_text(source).map_err(PatchError::from)?;
        let normalized = dsh_fs_fs::normalize_line_endings(&before);
        let ApplyHunksResult::Ok { after } = apply_hunks(&normalized, hunks) else {
            return Err(PatchError::new(FS_PATCH_MISMATCH, "injected mismatch"));
        };
        let outcome = self
            .inner
            .fs
            .write_text(destination, &after, None)
            .map_err(PatchError::from)?;
        Ok(MoveOutcome {
            source_before: Some(normalized),
            destination: outcome,
            source_deleted: false,
            source_failure: Some(PatchError::new(
                "FS_PERMISSION_DENIED",
                "cannot delete source",
            )),
        })
    }
}

#[test]
fn move_source_failure_keeps_destination_change_in_failed_outcome() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    let provider = PartialMoveProvider {
        inner: LocalPatchProvider::new(&fixture.fs),
    };
    let text = patch(&[&move_op("a", "b", "old", "new")]);
    let (outcomes, affected, _) = commit(fixture.run_with_provider(&provider, &text));
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].status(), "failed");
    let PatchOperationOutcome::Failed {
        failure, changes, ..
    } = &outcomes[0]
    else {
        panic!("expected failed outcome")
    };
    assert_eq!(failure.code, "FS_PERMISSION_DENIED");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].after.as_deref(), Some("new\n"));
    assert_eq!(affected, vec![changes[0].path.clone()]);
    assert_eq!(fixture.bytes("a"), "old\n");
    assert_eq!(fixture.bytes("b"), "new\n");
    assert!(
        fixture
            .observations
            .edit_intent(&fixture.target("b"))
            .is_ok()
    );
}

#[test]
fn report_json_uses_nested_operation_objects_and_discriminated_phases() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    let report = fixture.run(&patch(&[&update("a", "old", "new")]));
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(json["phase"], "commit");
    assert_eq!(json["outcomes"][0]["status"], "completed");
    assert_eq!(json["outcomes"][0]["operation"]["kind"], "update");
    assert!(json["outcomes"][0]["operation"]["patchLine"].is_number());
    assert!(json["outcomes"][0]["changes"][0]["path"].is_string());
}

#[test]
fn preflight_reports_exact_hunk_mismatch_line_stage_and_preview() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    let report = fixture.run(&patch(&[&update("a", "missing", "new")]));
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].failure.code, FS_PATCH_MISMATCH);
    assert_eq!(refusals[0].failure.hunk_line, Some(3));
    let display = fixture.target("a").display_path.display().to_string();
    assert_eq!(
        refusals[0].failure.message,
        format!(
            "cannot patch \"{display}\": hunk at patch line 3 (oldLines) does not match — missing"
        )
    );
    assert_eq!(fixture.bytes("a"), "old\n");
}

#[test]
fn preflight_rejects_move_to_alias_of_source() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    let report = fixture.run(&patch(&[&move_op("a", "./a", "old", "new")]));
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].failure.code, FS_SAME_TARGET);
    let display = fixture.target("a").display_path.display().to_string();
    assert_eq!(
        refusals[0].failure.message,
        format!("cannot move \"{display}\" to itself")
    );
    assert_eq!(fixture.bytes("a"), "old\n");
}

#[test]
fn preflight_rejects_nul_beyond_provider_sampling_window() {
    let fixture = Fixture::new();
    let binary = format!("{}\0tail\n", "text\n".repeat(2048));
    fixture.file("a", &binary);
    let report = fixture.run(&patch(&[
        &add("created", "new"),
        "*** Update File: a\n@@\n-text\n+new",
    ]));
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].failure.code, "FS_NOT_TEXT");
    let display = fixture.target("a").display_path.display().to_string();
    assert_eq!(
        refusals[0].failure.message,
        format!("cannot patch \"{display}\": binary file")
    );
    assert!(!fixture.root.join("created").exists());
    assert_eq!(fixture.bytes("a"), binary);
}

#[test]
fn preflight_rejects_repeated_delete_against_simulated_absence() {
    let fixture = Fixture::new();
    fixture.file("a", "old\n");
    let report = fixture.run(&patch(&[&delete("a"), &delete("a")]));
    let PatchExecutionReport::Preflight { refusals } = report else {
        panic!("expected preflight report: {report:?}")
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].operation.index, 1);
    assert_eq!(refusals[0].failure.code, "FS_NOT_FOUND");
    let display = fixture.target("a").display_path.display().to_string();
    assert_eq!(
        refusals[0].failure.message,
        format!("cannot delete \"{display}\": not found")
    );
    assert_eq!(fixture.bytes("a"), "old\n");
}

#[test]
fn sandbox_denial_mapping_uses_exact_marker_and_escalation_hint() {
    let policy = SandboxExecutionPolicy {
        mode: "read-only".into(),
        workspace_root: "/workspace".into(),
        additional_writable_roots: None,
        session_id: None,
    };
    let failure = patch_failure(
        &FsSandboxController,
        Some(&policy),
        PatchError::new("FS_SANDBOX_DENIED", "provider denial"),
        "/workspace/file",
    );
    assert_eq!(failure.code, "FS_SANDBOX_DENIED");
    assert_eq!(
        failure.message,
        "[sandbox: file access denied under read-only mode]\n[sandbox escalation available: retry this exact operation once with sandbox_permissions set to a wider mode and a justification if the user approves]"
    );
}
