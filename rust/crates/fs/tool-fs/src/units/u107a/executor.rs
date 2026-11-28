//! Native filesystem-tool execution facade.
//!
//! The Cordis plugin registry is still being ported by the core lanes. This
//! facade owns the complete provider-facing operation behavior independently:
//! validation, resolution, read windows, guarded writes/edits, patch preflight,
//! sequential commit, partial outcome truthfulness, and presentation metadata.

use super::diff::{FileDiff, compute_hunk_diffs};
use super::patch::{
    ApplyHunksResult, PatchExecutionReport, PatchFailure, PatchFileChange, PatchHunk,
    PatchOperation, PatchOperationOutcome, PatchOperationRecord, PatchRefusal, PatchToolValue,
    apply_hunks, parse_patch, patch_tool_value,
};
use super::text::{
    FileReadOutcome, ReadWindow, WindowResult, build_window, format_edit_output,
    format_read_output, format_write_output,
};
use dsh_fs_fs::{
    EditRequest, EntryKind, FileSystem, FsError, FsErrorCode, FsResult, FsTarget, FsVersion,
    WriteIntent,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadToolCaps {
    pub limit: usize,
    pub max_line_length: usize,
    pub max_bytes: usize,
    pub stream_min_size: u64,
}

impl Default for ReadToolCaps {
    fn default() -> Self {
        Self {
            limit: super::text::READ_LIMIT,
            max_line_length: super::text::READ_MAX_LINE_LENGTH,
            max_bytes: super::text::READ_MAX_BYTES,
            stream_min_size: super::text::STREAM_MIN_SIZE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadToolValue {
    pub path: String,
    pub offset: usize,
    pub lines: Vec<super::text::FileTextLine>,
    #[serde(rename = "totalLines")]
    pub total_lines: usize,
    #[serde(rename = "truncatedByBytes", default, skip_serializing_if = "is_false")]
    pub truncated_by_bytes: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadToolResult {
    pub value: ReadToolValue,
    pub text: String,
    pub meta: super::text::FsReadMeta,
}

pub fn language_hint_for_path(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "ts" | "tsx" | "mts" | "cts" => "ts",
        "js" | "jsx" | "mjs" | "cjs" => "js",
        "rs" => "rust",
        "py" | "pyi" => "python",
        "json" => "json",
        "md" | "markdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "sh" | "bash" => "bash",
        "zsh" => "zsh",
        "yml" | "yaml" => "yaml",
        "toml" => "toml",
        "xml" => "xml",
        "go" => "go",
        "java" => "java",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "rb" => "ruby",
        "swift" => "swift",
        "kt" | "kts" => "kotlin",
        "sql" => "sql",
        _ => return None,
    })
}

/// Read one regular UTF-8 file through the provider and render the bounded
/// model-facing window. The provider performs binary/UTF-8 validation.
pub fn read_file(
    fs: &dyn FileSystem,
    requested_path: &Path,
    offset: usize,
    limit: usize,
    caps: ReadToolCaps,
) -> FsResult<ReadToolResult> {
    let target = fs.resolve(requested_path)?;
    let Some(info) = fs.stat(&target)? else {
        return Err(FsError::at(
            FsErrorCode::NotFound,
            "read",
            &target.display_path,
            "not found",
        ));
    };
    if info.kind != EntryKind::File {
        return Err(FsError::at(
            FsErrorCode::NotRegularFile,
            "read",
            &target.display_path,
            "not a regular file",
        ));
    }
    let text = fs.read_text(&target)?;
    let normalized = dsh_fs_fs::normalize_line_endings(&text);
    let window: WindowResult = build_window(
        [normalized.as_str()],
        ReadWindow {
            offset,
            limit: limit.min(caps.limit),
            max_line_length: caps.max_line_length,
            max_bytes: caps.max_bytes,
        },
        &target.display_path.display().to_string(),
    )?;
    let display = target.display_path.display().to_string();
    let outcome = FileReadOutcome {
        offset,
        lines: window.lines.clone(),
        total_lines: window.total_lines,
        truncated_by_bytes: window.truncated_by_bytes,
    };
    let path = target.key.display().to_string();
    Ok(ReadToolResult {
        value: ReadToolValue {
            path: path.clone(),
            offset,
            lines: window.lines.clone(),
            total_lines: window.total_lines,
            truncated_by_bytes: window.truncated_by_bytes,
        },
        text: format_read_output(&display, &outcome),
        meta: super::text::FsReadMeta {
            path,
            offset,
            lines: window.lines,
            total_lines: window.total_lines,
            lang: language_hint_for_path(&display).map(str::to_owned),
        },
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationToolResult {
    pub path: String,
    pub operation: Option<String>,
    pub before: Option<String>,
    pub after: String,
    pub text: String,
    pub diffs: Vec<FileDiff>,
}

pub fn write_file(
    fs: &dyn FileSystem,
    requested_path: &Path,
    content: &str,
    intent: Option<WriteIntent<'_>>,
) -> FsResult<MutationToolResult> {
    let target = fs.resolve(requested_path)?;
    let outcome = fs.write_text(&target, content, intent)?;
    let path = target.key.display().to_string();
    let operation = if outcome.created { "create" } else { "update" }.to_owned();
    let diffs = outcome.before.as_ref().map_or(Vec::new(), |before| {
        compute_hunk_diffs(&path, before, &outcome.after)
    });
    Ok(MutationToolResult {
        path: path.clone(),
        operation: Some(operation),
        before: outcome.before,
        after: outcome.after.clone(),
        text: format_write_output(&target.display_path.display().to_string(), outcome.created),
        diffs,
    })
}

pub fn edit_file(
    fs: &dyn FileSystem,
    requested_path: &Path,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
    expected: Option<&FsVersion>,
) -> FsResult<MutationToolResult> {
    let target = fs.resolve(requested_path)?;
    let outcome = fs.edit_text(
        &target,
        EditRequest {
            old: old_string,
            new: new_string,
            replace_all,
        },
        expected,
    )?;
    let path = target.key.display().to_string();
    Ok(MutationToolResult {
        path: path.clone(),
        operation: None,
        before: Some(outcome.before.clone()),
        after: outcome.after.clone(),
        text: format_edit_output(&target.display_path.display().to_string(), replace_all),
        diffs: compute_hunk_diffs(&path, &outcome.before, &outcome.after),
    })
}

/// Extended mutation operations required by apply_patch. The core fs service
/// contract is still owned by another migration unit; this narrow facade keeps
/// tool-patch behavior explicit while that integration lands.
pub trait PatchMutationBackend {
    fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[PatchHunk],
        expected: Option<&FsVersion>,
    ) -> FsResult<dsh_fs_fs::EditOutcome>;
    fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&FsVersion>,
    ) -> FsResult<Option<String>>;
    fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        hunks: &[PatchHunk],
        expected_source: Option<&FsVersion>,
    ) -> FsResult<MoveOutcome>;
}

#[derive(Debug)]
pub struct MoveOutcome {
    pub source_before: Option<String>,
    pub destination: dsh_fs_fs::WriteOutcome,
    pub source_deleted: bool,
    pub source_failure: Option<FsError>,
}

/// Generic patch backend over the public FileSystem contract plus host-path
/// deletion. It is exact for local provider targets; remote providers supply
/// their own implementation of the narrow trait.
pub struct FileSystemPatchBackend<'a> {
    pub fs: &'a dyn FileSystem,
}

impl PatchMutationBackend for FileSystemPatchBackend<'_> {
    fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[PatchHunk],
        expected: Option<&FsVersion>,
    ) -> FsResult<dsh_fs_fs::EditOutcome> {
        let metadata = self.fs.stat(target)?.ok_or_else(|| {
            FsError::at(
                FsErrorCode::NotFound,
                "patch",
                &target.display_path,
                "not found",
            )
        })?;
        if expected.is_some_and(|expected| *expected != metadata.version) {
            return Err(FsError::at(
                FsErrorCode::StaleVersion,
                "patch",
                &target.display_path,
                "file changed since it was read",
            ));
        }
        let original = self.fs.read_text(target)?;
        if original.contains('\0') {
            return Err(FsError::at(
                FsErrorCode::NotText,
                "patch",
                &target.display_path,
                "binary file",
            ));
        }
        let before = dsh_fs_fs::normalize_line_endings(&original);
        let after = match apply_hunks(&before, hunks) {
            ApplyHunksResult::Ok { after } => after,
            ApplyHunksResult::Failed { failure } => {
                let first = failure.pattern.first().cloned().unwrap_or_default();
                let preview: String = first.chars().take(81).collect();
                let preview = if first.chars().count() > 80 {
                    format!("{}…", preview.chars().take(80).collect::<String>())
                } else {
                    preview
                };
                return Err(FsError::new(
                    FsErrorCode::EditNotFound,
                    format!(
                        "cannot patch \"{}\": hunk at patch line {} ({}) does not match — {}",
                        target.display_path.display(),
                        failure.hunk_line_number,
                        failure.stage,
                        preview
                    ),
                ));
            }
        };
        let sample_end = original
            .char_indices()
            .nth(4096)
            .map_or(original.len(), |(index, _)| index);
        let sample = &original[..sample_end];
        let crlf = sample.matches("\r\n").count();
        let storage = if crlf > sample.matches('\n').count() - crlf {
            after.replace('\n', "\r\n")
        } else {
            after.clone()
        };
        let write = self.fs.write_text(
            target,
            &storage,
            Some(WriteIntent::ReplaceIfVersion(&metadata.version)),
        )?;
        Ok(dsh_fs_fs::EditOutcome {
            version: write.version,
            before,
            after: write.after,
        })
    }

    fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&FsVersion>,
    ) -> FsResult<Option<String>> {
        let metadata = self.fs.stat(target)?.ok_or_else(|| {
            FsError::at(
                FsErrorCode::NotFound,
                "delete",
                &target.display_path,
                "not found",
            )
        })?;
        if metadata.kind != EntryKind::File {
            return Err(FsError::at(
                FsErrorCode::NotRegularFile,
                "delete",
                &target.display_path,
                "not a regular file",
            ));
        }
        if expected.is_some_and(|expected| *expected != metadata.version) {
            return Err(FsError::at(
                FsErrorCode::StaleVersion,
                "delete",
                &target.display_path,
                "file changed since it was read",
            ));
        }
        let before = self
            .fs
            .read_text(target)
            .ok()
            .map(|text| dsh_fs_fs::normalize_line_endings(&text));
        std::fs::remove_file(&target.key)
            .map_err(|error| FsError::from_io("delete", &target.display_path, error))?;
        Ok(before)
    }

    fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        hunks: &[PatchHunk],
        expected_source: Option<&FsVersion>,
    ) -> FsResult<MoveOutcome> {
        let source_info = self.fs.stat(source)?.ok_or_else(|| {
            FsError::at(
                FsErrorCode::NotFound,
                "move",
                &source.display_path,
                "not found",
            )
        })?;
        if expected_source.is_some_and(|expected| *expected != source_info.version) {
            return Err(FsError::at(
                FsErrorCode::StaleVersion,
                "move",
                &source.display_path,
                "file changed since it was read",
            ));
        }
        let original = self.fs.read_text(source)?;
        let before = dsh_fs_fs::normalize_line_endings(&original);
        let after = match apply_hunks(&before, hunks) {
            ApplyHunksResult::Ok { after } => after,
            ApplyHunksResult::Failed { failure } => {
                return Err(FsError::new(
                    FsErrorCode::EditNotFound,
                    format!(
                        "cannot patch \"{}\": hunk at patch line {} ({}) does not match",
                        source.display_path.display(),
                        failure.hunk_line_number,
                        failure.stage
                    ),
                ));
            }
        };
        let destination_result = self.fs.write_text(destination, &after, None)?;
        let source_before = Some(before);
        match std::fs::remove_file(&source.key) {
            Ok(()) => Ok(MoveOutcome {
                source_before,
                destination: destination_result,
                source_deleted: true,
                source_failure: None,
            }),
            Err(error) => Ok(MoveOutcome {
                source_before,
                destination: destination_result,
                source_deleted: false,
                source_failure: Some(FsError::from_io("delete", &source.display_path, error)),
            }),
        }
    }
}

#[derive(Debug, Clone)]
enum PlannedKind {
    Add {
        content: String,
    },
    Update {
        hunks: Vec<PatchHunk>,
    },
    Delete,
    Move {
        destination: FsTarget,
        hunks: Vec<PatchHunk>,
    },
}

#[derive(Debug, Clone)]
struct PlannedOperation {
    record: PatchOperationRecord,
    target: FsTarget,
    raw_path: String,
    kind: PlannedKind,
}

fn operation_kind_name(operation: &PatchOperation) -> &'static str {
    match operation {
        PatchOperation::Add { .. } => "add",
        PatchOperation::Delete { .. } => "delete",
        PatchOperation::Update { move_to, .. } if move_to.is_some() => "move",
        PatchOperation::Update { .. } => "update",
    }
}

fn resolve_operations(
    fs: &dyn FileSystem,
    parsed: &[PatchOperation],
) -> (Vec<PlannedOperation>, Vec<PatchRefusal>) {
    let mut operations = Vec::new();
    let mut refusals = Vec::new();
    for (index, operation) in parsed.iter().enumerate() {
        let raw_path = operation.path().to_owned();
        let kind_name = operation_kind_name(operation);
        let resolve_one = |path: &str| fs.resolve(Path::new(path));
        let target = match resolve_one(&raw_path) {
            Ok(target) => target,
            Err(error) => {
                refusals.push(PatchRefusal {
                    operation: PatchOperationRecord {
                        index,
                        kind: kind_name.into(),
                        path: raw_path.clone(),
                        destination: None,
                        patch_line: operation.line_number(),
                    },
                    failure: PatchFailure {
                        code: error.code.as_str().into(),
                        message: error.to_string(),
                        hunk_line: None,
                    },
                });
                continue;
            }
        };
        let record_path = target.display_path.display().to_string();
        let (kind, destination_display) = match operation {
            PatchOperation::Add { content, .. } => (
                PlannedKind::Add {
                    content: content.clone(),
                },
                None,
            ),
            PatchOperation::Delete { .. } => (PlannedKind::Delete, None),
            PatchOperation::Update { hunks, move_to, .. } => {
                if let Some(move_to) = move_to {
                    match resolve_one(move_to) {
                        Ok(destination) => (
                            PlannedKind::Move {
                                destination: destination.clone(),
                                hunks: hunks.clone(),
                            },
                            Some(destination.display_path.display().to_string()),
                        ),
                        Err(error) => {
                            refusals.push(PatchRefusal {
                                operation: PatchOperationRecord {
                                    index,
                                    kind: kind_name.into(),
                                    path: record_path,
                                    destination: Some(move_to.clone()),
                                    patch_line: operation.line_number(),
                                },
                                failure: PatchFailure {
                                    code: error.code.as_str().into(),
                                    message: error.to_string(),
                                    hunk_line: None,
                                },
                            });
                            continue;
                        }
                    }
                } else {
                    (
                        PlannedKind::Update {
                            hunks: hunks.clone(),
                        },
                        None,
                    )
                }
            }
        };
        operations.push(PlannedOperation {
            record: PatchOperationRecord {
                index,
                kind: kind_name.into(),
                path: record_path,
                destination: destination_display,
                patch_line: operation.line_number(),
            },
            target,
            raw_path,
            kind,
        });
    }
    (operations, refusals)
}

#[derive(Clone)]
struct SimulatedFile {
    exists: bool,
    version: Option<FsVersion>,
    kind: Option<EntryKind>,
    content: Option<String>,
}

fn simulate_preflight(
    fs: &dyn FileSystem,
    operations: &[PlannedOperation],
) -> FsResult<Vec<PatchRefusal>> {
    let mut states: HashMap<PathBuf, SimulatedFile> = HashMap::new();
    let mut refusals = Vec::new();

    for operation in operations {
        let result: Result<(), PatchFailure> = (|| {
            if matches!(operation.kind, PlannedKind::Move { .. })
                && operation.target.key
                    == match &operation.kind {
                        PlannedKind::Move { destination, .. } => destination.key.clone(),
                        _ => unreachable!(),
                    }
            {
                return Err(PatchFailure {
                    code: "FS_SAME_TARGET".into(),
                    message: format!(
                        "cannot move \"{}\" to itself",
                        operation.target.display_path.display()
                    ),
                    hunk_line: None,
                });
            }
            let key = operation.target.key.clone();
            if !states.contains_key(&key) {
                let info = fs.stat(&operation.target).map_err(|error| PatchFailure {
                    code: error.code.as_str().into(),
                    message: error.to_string(),
                    hunk_line: None,
                })?;
                states.insert(
                    key.clone(),
                    SimulatedFile {
                        exists: info.is_some(),
                        version: info.as_ref().map(|info| info.version.clone()),
                        kind: info.as_ref().map(|info| info.kind),
                        content: None,
                    },
                );
            }
            let state = states.get(&key).cloned().expect("state inserted");
            match &operation.kind {
                PlannedKind::Add { .. } => {
                    states.insert(
                        key,
                        SimulatedFile {
                            exists: true,
                            version: None,
                            kind: Some(EntryKind::File),
                            content: Some(match &operation.kind {
                                PlannedKind::Add { content } => content.clone(),
                                _ => unreachable!(),
                            }),
                        },
                    );
                }
                PlannedKind::Delete => {
                    if !state.exists {
                        return Err(PatchFailure {
                            code: "FS_NOT_FOUND".into(),
                            message: format!(
                                "cannot delete \"{}\": not found",
                                operation.target.display_path.display()
                            ),
                            hunk_line: None,
                        });
                    }
                    states.insert(
                        key,
                        SimulatedFile {
                            exists: false,
                            version: None,
                            kind: None,
                            content: None,
                        },
                    );
                }
                PlannedKind::Update { hunks } | PlannedKind::Move { hunks, .. } => {
                    if !state.exists {
                        return Err(PatchFailure {
                            code: "FS_NOT_FOUND".into(),
                            message: format!(
                                "cannot {} \"{}\": not found",
                                if matches!(operation.kind, PlannedKind::Move { .. }) {
                                    "move"
                                } else {
                                    "update"
                                },
                                operation.target.display_path.display()
                            ),
                            hunk_line: None,
                        });
                    }
                    let content = match state.content {
                        Some(content) => content,
                        None => {
                            let text =
                                fs.read_text(&operation.target)
                                    .map_err(|error| PatchFailure {
                                        code: error.code.as_str().into(),
                                        message: error.to_string(),
                                        hunk_line: None,
                                    })?;
                            if text.contains('\0') {
                                return Err(PatchFailure {
                                    code: "FS_NOT_TEXT".into(),
                                    message: format!(
                                        "cannot patch \"{}\": binary file",
                                        operation.target.display_path.display()
                                    ),
                                    hunk_line: None,
                                });
                            }
                            dsh_fs_fs::normalize_line_endings(&text)
                        }
                    };
                    let after = match apply_hunks(&content, hunks) {
                        ApplyHunksResult::Ok { after } => after,
                        ApplyHunksResult::Failed { failure } => {
                            let first = failure.pattern.first().cloned().unwrap_or_default();
                            let mut chars = first.chars();
                            let preview: String = chars.by_ref().take(80).collect();
                            let preview = if chars.next().is_some() {
                                format!("{preview}…")
                            } else {
                                preview
                            };
                            return Err(PatchFailure {
                                code: "FS_PATCH_MISMATCH".into(),
                                message: format!(
                                    "cannot patch \"{}\": hunk at patch line {} ({}) does not match — {}",
                                    operation.target.display_path.display(),
                                    failure.hunk_line_number,
                                    failure.stage,
                                    preview
                                ),
                                hunk_line: Some(failure.hunk_line_number),
                            });
                        }
                    };
                    if let PlannedKind::Move { destination, .. } = &operation.kind {
                        states.insert(
                            destination.key.clone(),
                            SimulatedFile {
                                exists: true,
                                version: None,
                                kind: Some(EntryKind::File),
                                content: Some(after),
                            },
                        );
                        states.insert(
                            key,
                            SimulatedFile {
                                exists: false,
                                version: None,
                                kind: None,
                                content: None,
                            },
                        );
                    } else {
                        states.insert(
                            key,
                            SimulatedFile {
                                exists: true,
                                version: None,
                                kind: Some(EntryKind::File),
                                content: Some(after),
                            },
                        );
                    }
                }
            }
            Ok(())
        })();
        if let Err(failure) = result {
            refusals.push(PatchRefusal {
                operation: operation.record.clone(),
                failure,
            });
        }
    }
    Ok(refusals)
}

fn skipped(operation: &PlannedOperation) -> PatchOperationOutcome {
    PatchOperationOutcome {
        operation: operation.record.clone(),
        status: "skipped".into(),
        code: None,
        message: None,
        hunk_line: None,
        changes: None,
    }
}

fn failure_outcome(
    operation: &PlannedOperation,
    status: &str,
    error: &FsError,
    changes: Option<Vec<PatchFileChange>>,
) -> PatchOperationOutcome {
    PatchOperationOutcome {
        operation: operation.record.clone(),
        status: status.into(),
        code: Some(error.code.as_str().into()),
        message: Some(error.to_string()),
        hunk_line: None,
        changes,
    }
}

fn mutation_targets(operation: &PlannedOperation) -> Vec<FsTarget> {
    match &operation.kind {
        PlannedKind::Move { destination, .. } => {
            vec![destination.clone(), operation.target.clone()]
        }
        _ => vec![operation.target.clone()],
    }
}

fn unchanged(fs: &dyn FileSystem, before: &[(FsTarget, Option<FsVersion>)]) -> bool {
    before.iter().all(|(target, version)| {
        fs.stat(target).ok().flatten().map(|info| info.version) == *version
    })
}

/// Parse, preflight, and sequentially commit a patch. A preflight refusal
/// prevents every write. Commit failure stops later operations without rollback
/// and reports unknown when post-failure target versions no longer match the
/// pre-operation observations.
pub fn execute_patch(
    fs: &dyn FileSystem,
    backend: &dyn PatchMutationBackend,
    patch_text: &str,
) -> Result<PatchToolValue, super::patch::PatchToolError> {
    let report = execute_patch_report(fs, backend, patch_text);
    patch_tool_value(report)
}

pub fn execute_patch_report(
    fs: &dyn FileSystem,
    backend: &dyn PatchMutationBackend,
    patch_text: &str,
) -> PatchExecutionReport {
    let parsed = match parse_patch(patch_text) {
        Ok(parsed) => parsed,
        Err(error) => {
            return PatchExecutionReport::Syntax {
                failure: PatchFailure {
                    code: "PATCH_SYNTAX".into(),
                    message: error.to_string(),
                    hunk_line: Some(error.line_number),
                },
            };
        }
    };
    let (operations, mut refusals) = resolve_operations(fs, &parsed);
    if let Ok(mut preflight) = simulate_preflight(fs, &operations) {
        refusals.append(&mut preflight);
    }
    if !refusals.is_empty() {
        refusals.sort_by_key(|refusal| refusal.operation.index);
        return PatchExecutionReport::Preflight { refusals };
    }

    let mut outcomes: Vec<PatchOperationOutcome> = operations.iter().map(skipped).collect();
    let mut affected_paths = Vec::new();
    let cancelled = false;
    for (index, operation) in operations.iter().enumerate() {
        let before: Vec<(FsTarget, Option<FsVersion>)> = mutation_targets(operation)
            .into_iter()
            .map(|target| {
                let version = fs.stat(&target).ok().flatten().map(|info| info.version);
                (target, version)
            })
            .collect();
        let result: Result<(String, Option<Vec<PatchFileChange>>), FsError> =
            (|| match &operation.kind {
                PlannedKind::Add { content } => {
                    let result = fs.write_text(&operation.target, content, None)?;
                    affected_paths.push(operation.target.key.display().to_string());
                    Ok((
                        "completed".into(),
                        Some(vec![PatchFileChange {
                            path: operation.target.key.display().to_string(),
                            before: result.before,
                            after: Some(result.after),
                        }]),
                    ))
                }
                PlannedKind::Update { hunks } => {
                    let result = backend.patch_text(&operation.target, hunks, None)?;
                    affected_paths.push(operation.target.key.display().to_string());
                    Ok((
                        "completed".into(),
                        Some(vec![PatchFileChange {
                            path: operation.target.key.display().to_string(),
                            before: Some(result.before),
                            after: Some(result.after),
                        }]),
                    ))
                }
                PlannedKind::Delete => {
                    let before_text = backend.delete_file(&operation.target, None)?;
                    affected_paths.push(operation.target.key.display().to_string());
                    Ok((
                        "completed".into(),
                        Some(vec![PatchFileChange {
                            path: operation.target.key.display().to_string(),
                            before: before_text,
                            after: None,
                        }]),
                    ))
                }
                PlannedKind::Move { destination, hunks } => {
                    let result = backend.move_file(&operation.target, destination, hunks, None)?;
                    affected_paths.push(destination.key.display().to_string());
                    let mut changes = vec![PatchFileChange {
                        path: destination.key.display().to_string(),
                        before: result.destination.before.clone(),
                        after: Some(result.destination.after.clone()),
                    }];
                    if result.source_deleted {
                        affected_paths.push(operation.target.key.display().to_string());
                        changes.push(PatchFileChange {
                            path: operation.target.key.display().to_string(),
                            before: result.source_before,
                            after: None,
                        });
                        Ok(("completed".into(), Some(changes)))
                    } else if let Some(error) = result.source_failure {
                        Err(error)
                    } else {
                        Ok(("completed".into(), Some(changes)))
                    }
                }
            })();
        match result {
            Ok((status, changes)) => {
                outcomes[index] = PatchOperationOutcome {
                    operation: operation.record.clone(),
                    status,
                    code: None,
                    message: None,
                    hunk_line: None,
                    changes,
                };
            }
            Err(error) => {
                let status = if unchanged(fs, &before) {
                    "failed"
                } else {
                    "unknown"
                };
                outcomes[index] = failure_outcome(operation, status, &error, None);
                break;
            }
        }
    }
    affected_paths.sort();
    affected_paths.dedup();
    PatchExecutionReport::Commit {
        outcomes,
        affected_paths,
        cancelled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_fs_fs_local::LocalFileSystem;

    #[test]
    fn write_edit_read_round_trip_through_provider() {
        let root = tempfile::tempdir().unwrap();
        let local = LocalFileSystem::new(root.path(), 1024).unwrap();
        write_file(&local, Path::new("a.txt"), "one\n", None).unwrap();
        let edit = edit_file(&local, Path::new("a.txt"), "one", "two", false, None).unwrap();
        assert_eq!(edit.after, "two\n");
        let read = read_file(&local, Path::new("a.txt"), 1, 10, ReadToolCaps::default()).unwrap();
        assert_eq!(read.value.lines[0].text, "two");
    }
}
