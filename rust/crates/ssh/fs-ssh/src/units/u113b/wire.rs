use dsh_fs_fs::{FsTarget, FsVersion};
use dsh_sandbox_sandbox::units::u110b::SandboxMode;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned, de::Error as DeError,
};
use serde_json::Value;

/// Stable filesystem failure codes shared by the TypeScript provider and the
/// private SSH helper wire protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RemoteFsErrorCode {
    NotFound,
    NotDirectory,
    NotText,
    NotRegularFile,
    TooLarge,
    PermissionDenied,
    SandboxDenied,
    IoError,
    StaleVersion,
    NotObserved,
    AmbiguousEdit,
    EditNotFound,
    Aborted,
    PatchMismatch,
    SameTarget,
    AlreadyExists,
}

impl RemoteFsErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "FS_NOT_FOUND",
            Self::NotDirectory => "FS_NOT_DIRECTORY",
            Self::NotText => "FS_NOT_TEXT",
            Self::NotRegularFile => "FS_NOT_REGULAR_FILE",
            Self::TooLarge => "FS_TOO_LARGE",
            Self::PermissionDenied => "FS_PERMISSION_DENIED",
            Self::SandboxDenied => "FS_SANDBOX_DENIED",
            Self::IoError => "FS_IO_ERROR",
            Self::StaleVersion => "FS_STALE_VERSION",
            Self::NotObserved => "FS_NOT_OBSERVED",
            Self::AmbiguousEdit => "FS_AMBIGUOUS_EDIT",
            Self::EditNotFound => "FS_EDIT_NOT_FOUND",
            Self::Aborted => "FS_ABORTED",
            Self::PatchMismatch => "FS_PATCH_MISMATCH",
            Self::SameTarget => "FS_SAME_TARGET",
            Self::AlreadyExists => "FS_ALREADY_EXISTS",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "FS_NOT_FOUND" => Self::NotFound,
            "FS_NOT_DIRECTORY" => Self::NotDirectory,
            "FS_NOT_TEXT" => Self::NotText,
            "FS_NOT_REGULAR_FILE" => Self::NotRegularFile,
            "FS_TOO_LARGE" => Self::TooLarge,
            "FS_PERMISSION_DENIED" => Self::PermissionDenied,
            "FS_SANDBOX_DENIED" => Self::SandboxDenied,
            "FS_IO_ERROR" => Self::IoError,
            "FS_STALE_VERSION" => Self::StaleVersion,
            "FS_NOT_OBSERVED" => Self::NotObserved,
            "FS_AMBIGUOUS_EDIT" => Self::AmbiguousEdit,
            "FS_EDIT_NOT_FOUND" => Self::EditNotFound,
            "FS_ABORTED" => Self::Aborted,
            "FS_PATCH_MISMATCH" => Self::PatchMismatch,
            "FS_SAME_TARGET" => Self::SameTarget,
            "FS_ALREADY_EXISTS" => Self::AlreadyExists,
            _ => return None,
        })
    }
}

impl Serialize for RemoteFsErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RemoteFsErrorCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value)
            .ok_or_else(|| D::Error::custom(format!("unknown filesystem error code {value:?}")))
    }
}

/// A fully specified file-effect policy as serialized to the SSH helper.
/// Unlike the host-side sandbox policy type, this wire form preserves the
/// optional fields of SandboxExecutionPolicy exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

impl ExecutionPolicy {
    pub fn new(mode: SandboxMode, workspace_root: impl Into<String>) -> Self {
        Self {
            mode,
            workspace_root: workspace_root.into(),
            additional_writable_roots: None,
            session_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatKind {
    File,
    Directory,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatInfo {
    pub version: FsVersion,
    pub kind: StatKind,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    File,
    Directory,
    Symlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathInfo {
    pub version: FsVersion,
    pub kind: PathKind,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteDirEntry {
    pub name: String,
    pub kind: StatKind,
    pub target: FsTarget,
    pub version: Option<FsVersion>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOperation {
    Create,
    Update,
}

/// Outcome of a full-file write, preserving the `operation` discriminator
/// exposed by the TypeScript filesystem contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteWriteOutcome {
    pub operation: WriteOperation,
    pub version: FsVersion,
    pub before: Option<String>,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteOutcome {
    pub before: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveSourceFailure {
    pub code: RemoteFsErrorCode,
    pub message: String,
}

/// The SSH move result is a discriminated union: a retained source is a
/// published final outcome and must carry the source-removal failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveOutcome {
    SourceDeleted {
        source_before: Option<String>,
        destination: RemoteWriteOutcome,
    },
    SourceRetained {
        source_before: Option<String>,
        destination: RemoteWriteOutcome,
        source_failure: MoveSourceFailure,
    },
}

impl MoveOutcome {
    pub fn source_deleted(&self) -> bool {
        matches!(self, Self::SourceDeleted { .. })
    }
}

/// Parsed patch hunk shape admitted by the SSH helper boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchHunk {
    pub line_number: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
    pub is_end_of_file: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MoveOptions<'a> {
    pub hunks: Option<&'a [PatchHunk]>,
    pub expected_source: Option<&'a FsVersion>,
    pub expected_destination: Option<dsh_fs_fs::WriteIntent<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub offset: u64,
    pub length: u64,
}

/// Opaque identity of one open remote text iterator. The private SSH protocol
/// admits only UUID spellings; validation happens when `fs.stream` publishes
/// the identity, after which consumers must not parse or synthesize it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SshTextStreamId(String);

impl SshTextStreamId {
    pub(crate) fn from_validated(value: String) -> Self {
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// JSON Schema/Zod optional fields are absent-or-typed, not nullable. Serde's
/// plain `Option<T>` cannot distinguish those cases, so present-null values
/// are rejected here while `#[serde(default)]` keeps absence as `None`.
fn optional_nonnull<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Err(D::Error::custom("optional wire field must not be null"));
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(D::Error::custom)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TargetWire {
    pub target_key: String,
    pub display_path: String,
}

impl TargetWire {
    pub(crate) fn validate(self) -> Result<FsTarget, String> {
        if !self.target_key.starts_with('/') || self.target_key.contains('\0') {
            return Err("expected an absolute POSIX path".into());
        }
        Ok(FsTarget {
            key: self.target_key.into(),
            display_path: self.display_path.into(),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StatKindWire {
    File,
    Directory,
    Other,
}

impl StatKindWire {
    fn into_kind(self) -> StatKind {
        match self {
            Self::File => StatKind::File,
            Self::Directory => StatKind::Directory,
            Self::Other => StatKind::Other,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StatInfoWire {
    pub version: String,
    #[serde(rename = "type")]
    pub kind: StatKindWire,
    #[serde(default, deserialize_with = "optional_nonnull")]
    pub size: Option<u64>,
}

impl StatInfoWire {
    pub(crate) fn into_info(self) -> StatInfo {
        StatInfo {
            version: FsVersion(self.version),
            kind: self.kind.into_kind(),
            size: self.size,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PathKindWire {
    File,
    Directory,
    Symlink,
    Other,
}

impl PathKindWire {
    fn into_kind(self) -> PathKind {
        match self {
            Self::File => PathKind::File,
            Self::Directory => PathKind::Directory,
            Self::Symlink => PathKind::Symlink,
            Self::Other => PathKind::Other,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PathInfoWire {
    pub version: String,
    #[serde(rename = "type")]
    pub kind: PathKindWire,
    #[serde(default, deserialize_with = "optional_nonnull")]
    pub size: Option<u64>,
}

impl PathInfoWire {
    pub(crate) fn into_info(self) -> PathInfo {
        PathInfo {
            version: FsVersion(self.version),
            kind: self.kind.into_kind(),
            size: self.size,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EntryWire {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: StatKindWire,
    pub target: TargetWire,
    #[serde(default, deserialize_with = "optional_nonnull")]
    pub version: Option<String>,
    #[serde(default, deserialize_with = "optional_nonnull")]
    pub size: Option<u64>,
}

impl EntryWire {
    pub(crate) fn validate(self) -> Result<RemoteDirEntry, String> {
        Ok(RemoteDirEntry {
            name: self.name,
            kind: self.kind.into_kind(),
            target: self.target.validate()?,
            version: self.version.map(FsVersion),
            size: self.size,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WriteOperationWire {
    Create,
    Update,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteResultWire {
    pub operation: WriteOperationWire,
    pub version: String,
    #[serde(deserialize_with = "required_nullable")]
    pub before: Option<String>,
    pub after: String,
}

impl WriteResultWire {
    pub(crate) fn into_outcome(self) -> RemoteWriteOutcome {
        RemoteWriteOutcome {
            operation: match self.operation {
                WriteOperationWire::Create => WriteOperation::Create,
                WriteOperationWire::Update => WriteOperation::Update,
            },
            version: FsVersion(self.version),
            before: self.before,
            after: self.after,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditResultWire {
    pub version: String,
    pub before: String,
    pub after: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeleteResultWire {
    #[serde(deserialize_with = "required_nullable")]
    pub before: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StreamNextWire {
    pub done: bool,
    pub value: String,
}

impl<'de> Deserialize<'de> for MoveOutcome {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        parse_move_outcome(value).map_err(D::Error::custom)
    }
}

fn nullable_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match object.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be a string or null")),
        None => Err(format!("missing required field {key}")),
    }
}

fn parse_move_outcome(value: Value) -> Result<MoveOutcome, String> {
    let object = value.as_object().ok_or("move outcome must be an object")?;
    let source_deleted = object
        .get("sourceDeleted")
        .and_then(Value::as_bool)
        .ok_or("sourceDeleted must be a boolean")?;
    let required: &[&str] = if source_deleted {
        &["sourceBefore", "destination", "sourceDeleted"]
    } else {
        &[
            "sourceBefore",
            "destination",
            "sourceDeleted",
            "sourceFailure",
        ]
    };
    if object.len() != required.len() || !required.iter().all(|key| object.contains_key(*key)) {
        return Err(if source_deleted {
            "source-deleted move outcome must contain exactly sourceBefore, destination, and sourceDeleted".into()
        } else {
            "source-retained move outcome must contain exactly sourceBefore, destination, sourceDeleted, and sourceFailure".into()
        });
    }
    let source_before = nullable_string(object, "sourceBefore")?;
    let destination_value = object
        .get("destination")
        .cloned()
        .ok_or("missing required field destination")?;
    let destination: WriteResultWire = serde_json::from_value(destination_value)
        .map_err(|error| format!("invalid move destination: {error}"))?;
    let destination = destination.into_outcome();
    if source_deleted {
        return Ok(MoveOutcome::SourceDeleted {
            source_before,
            destination,
        });
    }
    let failure_value = object
        .get("sourceFailure")
        .cloned()
        .ok_or("missing required field sourceFailure")?;
    let failure_object = failure_value
        .as_object()
        .ok_or("sourceFailure must be an object")?;
    if failure_object.len() != 2
        || !failure_object.contains_key("code")
        || !failure_object.contains_key("message")
    {
        return Err("sourceFailure must contain exactly code and message".into());
    }
    let code = failure_object
        .get("code")
        .and_then(Value::as_str)
        .and_then(RemoteFsErrorCode::parse)
        .ok_or("sourceFailure.code must be a filesystem error code")?;
    let message = failure_object
        .get("message")
        .and_then(Value::as_str)
        .ok_or("sourceFailure.message must be a string")?
        .to_owned();
    Ok(MoveOutcome::SourceRetained {
        source_before,
        destination,
        source_failure: MoveSourceFailure { code, message },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn optional_wire_fields_reject_present_null_but_accept_absence() {
        let absent = serde_json::from_value::<StatInfoWire>(json!({
            "version": "v", "type": "file"
        }))
        .unwrap();
        assert_eq!(absent.size, None);
        assert!(
            serde_json::from_value::<StatInfoWire>(json!({
                "version": "v", "type": "file", "size": null
            }))
            .is_err()
        );
    }

    #[test]
    fn required_nullable_before_rejects_missing_and_accepts_null() {
        assert!(
            serde_json::from_value::<WriteResultWire>(json!({
                "operation": "create", "version": "v", "after": ""
            }))
            .is_err()
        );
        let parsed = serde_json::from_value::<WriteResultWire>(json!({
            "operation": "create", "version": "v", "before": null, "after": ""
        }))
        .unwrap();
        assert_eq!(parsed.before, None);
    }

    #[test]
    fn move_outcome_discriminates_strictly() {
        let destination = json!({"operation":"create","version":"v","before":null,"after":""});
        assert!(matches!(
            serde_json::from_value::<MoveOutcome>(json!({
                "sourceBefore": null, "destination": destination, "sourceDeleted": true
            })),
            Ok(MoveOutcome::SourceDeleted { .. })
        ));
        assert!(
            serde_json::from_value::<MoveOutcome>(json!({
                "sourceBefore": null, "destination": destination, "sourceDeleted": false
            }))
            .is_err()
        );
    }
}
