mod stream;
mod wire;

pub use stream::RemoteTextStream;
pub use wire::{
    ByteRange, DeleteOutcome, ExecutionPolicy, MoveOptions, MoveOutcome, MoveSourceFailure,
    PatchHunk, PathInfo, PathKind, RemoteDirEntry, RemoteFsErrorCode, RemoteWriteOutcome,
    SshTextStreamId, StatInfo, StatKind, WriteOperation,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use dsh_fs_fs::{
    DirEntry, EditOutcome, EditRequest, EntryKind, FileSystem, FsError, FsErrorCode, FsInfo,
    FsResult, FsTarget, FsVersion, WriteIntent, WriteOutcome,
};
use dsh_sandbox_sandbox::units::u110b::{Policy, SandboxMode};
use dsh_ssh_ssh_helper_runtime::units::u106c::Transport;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::error::Error;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wire::{
    DeleteResultWire, EditResultWire, EntryWire, PathInfoWire, StatInfoWire, StreamNextWire,
    TargetWire, WriteResultWire,
};

/// Cancellation state mirroring the AbortSignal reason and one-shot abortion
/// semantics needed by this provider. The current synchronous transport cannot
/// be interrupted while it is blocked, but every request boundary and every
/// stream pull observes cancellation before and after the transport call.
#[derive(Debug, Clone)]
pub struct AbortSignal {
    inner: Arc<AbortState>,
}

#[derive(Debug)]
struct AbortState {
    aborted: AtomicBool,
    reason: Mutex<String>,
}

impl Default for AbortSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortSignal {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(AbortState {
                aborted: AtomicBool::new(false),
                reason: Mutex::new("This operation was aborted".into()),
            }),
        }
    }

    pub fn is_aborted(&self) -> bool {
        self.inner.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> String {
        self.inner
            .reason
            .lock()
            .expect("abort reason mutex poisoned")
            .clone()
    }

    fn abort_once(&self, reason: String) {
        let mut stored = self
            .inner
            .reason
            .lock()
            .expect("abort reason mutex poisoned");
        if !self.inner.aborted.swap(true, Ordering::SeqCst) {
            *stored = reason;
        }
    }
}

#[derive(Debug, Clone)]
pub struct AbortController {
    signal: AbortSignal,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            signal: AbortSignal::new(),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    pub fn abort(&self) {
        self.signal.abort_once("This operation was aborted".into());
    }

    pub fn abort_with_reason(&self, reason: impl Into<String>) {
        self.signal.abort_once(reason.into());
    }
}

/// Filesystem error preserving every wire code defined by
/// `@deepseek-ai/dsh-fs`, including codes the current legacy Rust filesystem
/// vocabulary has not yet grown.
#[derive(Debug)]
pub struct SshFsError {
    pub code: RemoteFsErrorCode,
    message: String,
    source: Option<Box<dyn Error + Send + Sync + 'static>>,
}

pub type SshFsResult<T> = Result<T, SshFsError>;

impl SshFsError {
    pub fn new(code: RemoteFsErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            source: None,
        }
    }

    pub fn with_source(
        code: RemoteFsErrorCode,
        message: impl Into<String>,
        source: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            source: Some(Box::new(source)),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SshFsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SshFsError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_ref()
            .map(|source| source.as_ref() as &(dyn Error + 'static))
    }
}

impl From<SshFsError> for FsError {
    fn from(error: SshFsError) -> Self {
        let code = match error.code {
            RemoteFsErrorCode::NotFound => FsErrorCode::NotFound,
            RemoteFsErrorCode::NotDirectory => FsErrorCode::NotDirectory,
            RemoteFsErrorCode::NotText => FsErrorCode::NotText,
            RemoteFsErrorCode::NotRegularFile => FsErrorCode::NotRegularFile,
            RemoteFsErrorCode::TooLarge => FsErrorCode::TooLarge,
            RemoteFsErrorCode::PermissionDenied => FsErrorCode::PermissionDenied,
            RemoteFsErrorCode::SandboxDenied => FsErrorCode::SandboxDenied,
            RemoteFsErrorCode::IoError
            | RemoteFsErrorCode::Aborted
            | RemoteFsErrorCode::PatchMismatch
            | RemoteFsErrorCode::SameTarget
            | RemoteFsErrorCode::AlreadyExists => FsErrorCode::IoError,
            RemoteFsErrorCode::StaleVersion => FsErrorCode::StaleVersion,
            RemoteFsErrorCode::NotObserved => FsErrorCode::NotObserved,
            RemoteFsErrorCode::AmbiguousEdit => FsErrorCode::AmbiguousEdit,
            RemoteFsErrorCode::EditNotFound => FsErrorCode::EditNotFound,
        };
        FsError::new(code, error.message)
    }
}

/// Per-call sandbox-policy seam used by the TypeScript `sandboxPolicy`
/// service. Implementations resolve a fresh policy for each mutation because
/// session mode, workspace root, grants, and session identity may change
/// between calls.
pub trait SandboxPolicyProvider: Send + Sync {
    fn default_mode(&self) -> SandboxMode;
    fn resolve_execution_policy(&self) -> SshFsResult<ExecutionPolicy>;
}

impl SandboxPolicyProvider for Policy {
    fn default_mode(&self) -> SandboxMode {
        self.mode
    }

    fn resolve_execution_policy(&self) -> SshFsResult<ExecutionPolicy> {
        execution_policy_from_static_policy(self)
    }
}

/// Injection contract of the TypeScript `SshFileSystem` service.
pub const SSH_FILE_SYSTEM_INJECT: [&str; 2] = ["ssh", "sandboxPolicy"];

/// Remote POSIX filesystem paired with the SSH helper transport and the
/// deployment sandbox policy.
#[derive(Clone)]
pub struct RemoteFileSystem {
    transport: Arc<dyn Transport>,
    sandbox_policy: Arc<dyn SandboxPolicyProvider>,
}

/// Source-compatible service name; `RemoteFileSystem` names the Rust backend
/// role, while the TypeScript class and default export are `SshFileSystem`.
pub type SshFileSystem = RemoteFileSystem;

impl RemoteFileSystem {
    pub const INJECT: [&str; 2] = SSH_FILE_SYSTEM_INJECT;

    pub fn new(transport: Arc<dyn Transport>, policy: Policy) -> Self {
        Self::with_sandbox_policy_provider(transport, Arc::new(policy))
    }

    pub fn with_sandbox_policy_provider(
        transport: Arc<dyn Transport>,
        sandbox_policy: Arc<dyn SandboxPolicyProvider>,
    ) -> Self {
        Self {
            transport,
            sandbox_policy,
        }
    }

    /// Default sandbox mode advertised by the TypeScript service.
    pub fn sandbox_mode(&self) -> SandboxMode {
        self.sandbox_policy.default_mode()
    }

    /// Remote canonical paths are process paths in the SSH execution world.
    pub fn process_path(&self, target: &FsTarget) -> String {
        target.key.to_string_lossy().into_owned()
    }

    /// SSH remote targets have no host-path mapping.
    pub fn process_path_from_host_path(&self, _host_path: &str) -> Option<String> {
        None
    }

    /// Encode the canonical remote POSIX path as Node's `pathToFileURL` href.
    /// The helper execution world is POSIX even when the harness host is not,
    /// so backslashes are filename bytes and are percent-encoded rather than
    /// treated as separators.
    pub fn file_url(&self, target: &FsTarget) -> String {
        let normalized = normalize_file_url_path(&self.process_path(target));
        format!("file://{}", encode_file_url_path(&normalized))
    }

    /// Lexical POSIX containment over canonical target identities. Equality is
    /// containment; a sibling sharing only a string prefix is not contained.
    pub fn contains(&self, parent: &FsTarget, child: &FsTarget) -> bool {
        let parent_path = self.process_path(parent);
        let child_path = self.process_path(child);
        let parent = posix_components(&parent_path);
        let child = posix_components(&child_path);
        parent.len() <= child.len()
            && parent
                .iter()
                .zip(child.iter())
                .all(|(parent, child)| parent == child)
    }

    /// Filesystem watching is intentionally unsupported by this remote backend;
    /// the rejection happens locally without a remote round trip.
    pub fn watch<T>(&self, signal: Option<&AbortSignal>) -> SshFsResult<T> {
        self.check_abort(signal)?;
        Err(SshFsError::new(
            RemoteFsErrorCode::IoError,
            "Filesystem watching is not supported by this provider.",
        ))
    }

    /// Resolve a path through the remote helper. `cwd` is forwarded in its
    /// original spelling; canonicalization is deliberately helper-owned.
    pub fn resolve(
        &self,
        path: &str,
        cwd: Option<&str>,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<FsTarget> {
        let mut payload = json!({ "path": path });
        if let Some(cwd) = cwd {
            payload["cwd"] = Value::String(cwd.into());
        }
        self.request::<TargetWire>("fs.resolve", payload, signal)?
            .validate()
            .map_err(|detail| protocol("fs.resolve", detail))
    }

    pub fn stat(
        &self,
        target: &FsTarget,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<Option<StatInfo>> {
        Ok(self
            .request::<Option<StatInfoWire>>(
                "fs.stat",
                json!({ "target": wire_target(target)? }),
                signal,
            )?
            .map(StatInfoWire::into_info))
    }

    /// Inspect a remote path without following its final symlink.
    pub fn lstat(
        &self,
        path: &str,
        cwd: Option<&str>,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<Option<PathInfo>> {
        let mut payload = json!({ "path": path });
        if let Some(cwd) = cwd {
            payload["cwd"] = Value::String(cwd.into());
        }
        Ok(self
            .request::<Option<PathInfoWire>>("fs.lstat", payload, signal)?
            .map(PathInfoWire::into_info))
    }

    pub fn read_text(
        &self,
        target: &FsTarget,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<String> {
        self.request(
            "fs.readText",
            json!({ "target": wire_target(target)? }),
            signal,
        )
    }

    /// Open a bounded pull iterator over remote decoded text chunks.
    pub fn stream_text(
        &self,
        target: &FsTarget,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<RemoteTextStream> {
        let id: String = self.request(
            "fs.stream",
            json!({ "target": wire_target(target)? }),
            signal,
        )?;
        if dsh_prelude::uuid::Uuid::parse_str(&id).is_err() {
            return Err(protocol("fs.stream", "expected a UUID text stream id"));
        }
        Ok(RemoteTextStream::new(
            self.clone(),
            SshTextStreamId::from_validated(id),
            signal.cloned(),
        ))
    }

    pub fn read_bytes(
        &self,
        target: &FsTarget,
        max_bytes: u64,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<Vec<u8>> {
        let encoded: String = self.request(
            "fs.readBytes",
            json!({ "target": wire_target(target)?, "maxBytes": max_bytes }),
            signal,
        )?;
        decode_bounded_base64("fs.readBytes", &encoded, max_bytes)
    }

    pub fn read_byte_range(
        &self,
        target: &FsTarget,
        range: ByteRange,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<Vec<u8>> {
        let encoded: String = self.request(
            "fs.readRange",
            json!({
                "target": wire_target(target)?,
                "offset": range.offset,
                "length": range.length,
            }),
            signal,
        )?;
        decode_bounded_base64("fs.readRange", &encoded, range.length)
    }

    pub fn list_dir(
        &self,
        target: &FsTarget,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<Vec<RemoteDirEntry>> {
        self.request::<Vec<EntryWire>>(
            "fs.list",
            json!({ "target": wire_target(target)? }),
            signal,
        )?
        .into_iter()
        .map(|entry| {
            entry
                .validate()
                .map_err(|detail| protocol("fs.list", detail))
        })
        .collect()
    }

    pub fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        expected: Option<WriteIntent<'_>>,
        signal: Option<&AbortSignal>,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> SshFsResult<RemoteWriteOutcome> {
        let mut payload = json!({
            "target": wire_target(target)?,
            "content": content,
            "policy": self.policy_value(sandbox_policy)?,
        });
        if let Some(expected) = expected {
            payload["expected"] = write_intent_value(expected);
        }
        Ok(self
            .request::<WriteResultWire>("fs.write", payload, signal)?
            .into_outcome())
    }

    pub fn edit_text(
        &self,
        target: &FsTarget,
        edit: EditRequest<'_>,
        expected: Option<&FsVersion>,
        signal: Option<&AbortSignal>,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> SshFsResult<EditOutcome> {
        let mut payload = json!({
            "target": wire_target(target)?,
            "edit": {
                "oldString": edit.old,
                "newString": edit.new,
                "replaceAll": edit.replace_all,
            },
            "policy": self.policy_value(sandbox_policy)?,
        });
        if let Some(expected) = expected {
            payload["expected"] = json!({ "version": expected.0 });
        }
        let result: EditResultWire = self.request("fs.edit", payload, signal)?;
        Ok(EditOutcome {
            version: FsVersion(result.version),
            before: result.before,
            after: result.after,
        })
    }

    pub fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[PatchHunk],
        expected: Option<&FsVersion>,
        signal: Option<&AbortSignal>,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> SshFsResult<EditOutcome> {
        let mut payload = json!({
            "target": wire_target(target)?,
            "hunks": hunks,
            "policy": self.policy_value(sandbox_policy)?,
        });
        if let Some(expected) = expected {
            payload["expected"] = json!({ "version": expected.0 });
        }
        let result: EditResultWire = self.request("fs.patch", payload, signal)?;
        Ok(EditOutcome {
            version: FsVersion(result.version),
            before: result.before,
            after: result.after,
        })
    }

    pub fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&FsVersion>,
        signal: Option<&AbortSignal>,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> SshFsResult<DeleteOutcome> {
        let mut payload = json!({
            "target": wire_target(target)?,
            "policy": self.policy_value(sandbox_policy)?,
        });
        if let Some(expected) = expected {
            payload["expected"] = json!({ "version": expected.0 });
        }
        let result: DeleteResultWire = self.request("fs.delete", payload, signal)?;
        Ok(DeleteOutcome {
            before: result.before,
        })
    }

    pub fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        options: MoveOptions<'_>,
        signal: Option<&AbortSignal>,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> SshFsResult<MoveOutcome> {
        self.request(
            "fs.move",
            json!({
                "source": wire_target(source)?,
                "destination": wire_target(destination)?,
                "options": move_options_value(options)?,
                "policy": self.policy_value(sandbox_policy)?,
            }),
            signal,
        )
    }

    pub(crate) fn check_abort(&self, signal: Option<&AbortSignal>) -> SshFsResult<()> {
        if let Some(signal) = signal.filter(|signal| signal.is_aborted()) {
            return Err(SshFsError::new(RemoteFsErrorCode::Aborted, signal.reason()));
        }
        Ok(())
    }

    pub(crate) fn stream_next(
        &self,
        id: &SshTextStreamId,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<StreamNextWire> {
        self.request("fs.next", json!({ "id": id.as_str() }), signal)
    }

    pub(crate) fn stream_close(&self, id: &SshTextStreamId) -> SshFsResult<()> {
        let value: Value = self.request("fs.streamClose", json!({ "id": id.as_str() }), None)?;
        if value.is_null() {
            Ok(())
        } else {
            Err(protocol("fs.streamClose", "expected null"))
        }
    }

    fn request<T: DeserializeOwned>(
        &self,
        method: &'static str,
        payload: Value,
        signal: Option<&AbortSignal>,
    ) -> SshFsResult<T> {
        // The TypeScript provider forwards every operation to the SSH service
        // even when the signal is already aborted; cancellation is enforced by
        // that service boundary. This transport cannot receive the signal yet,
        // so preserve the call and settle as aborted immediately after it.
        let reply = self.transport.request(method, payload).map_err(|error| {
            let code = error
                .code
                .as_deref()
                .and_then(RemoteFsErrorCode::parse)
                .unwrap_or(if signal.is_some_and(AbortSignal::is_aborted) {
                    RemoteFsErrorCode::Aborted
                } else {
                    RemoteFsErrorCode::IoError
                });
            SshFsError::with_source(code, error.message.clone(), error)
        })?;
        self.check_abort(signal)?;
        serde_json::from_value(reply).map_err(|error| {
            let code = if signal.is_some_and(AbortSignal::is_aborted) {
                RemoteFsErrorCode::Aborted
            } else {
                RemoteFsErrorCode::IoError
            };
            SshFsError::with_source(code, error.to_string(), error)
        })
    }

    fn policy_value(&self, explicit: Option<&ExecutionPolicy>) -> SshFsResult<Value> {
        match explicit {
            Some(policy) => serde_json::to_value(policy).map_err(|error| protocol("policy", error)),
            None => serde_json::to_value(self.sandbox_policy.resolve_execution_policy()?)
                .map_err(|error| protocol("policy", error)),
        }
    }
}

impl FileSystem for RemoteFileSystem {
    fn resolve(&self, input: &Path) -> FsResult<FsTarget> {
        let input = path_string(input, "path").map_err(FsError::from)?;
        self.resolve(&input, None, None).map_err(FsError::from)
    }

    fn stat(&self, target: &FsTarget) -> FsResult<Option<FsInfo>> {
        self.stat(target, None)
            .map(|info| {
                info.map(|info| FsInfo {
                    version: info.version,
                    kind: legacy_stat_kind(info.kind),
                    size: info.size.unwrap_or(0),
                })
            })
            .map_err(FsError::from)
    }

    fn lstat(&self, input: &Path) -> FsResult<Option<FsInfo>> {
        let input = path_string(input, "path").map_err(FsError::from)?;
        self.lstat(&input, None, None)
            .map(|info| {
                info.map(|info| FsInfo {
                    version: info.version,
                    kind: legacy_path_kind(info.kind),
                    size: info.size.unwrap_or(0),
                })
            })
            .map_err(FsError::from)
    }

    fn list_dir(&self, target: &FsTarget) -> FsResult<Vec<DirEntry>> {
        self.list_dir(target, None)
            .map(|entries| {
                entries
                    .into_iter()
                    .map(|entry| DirEntry {
                        name: entry.name.into(),
                        target: entry.target,
                        info: entry.version.map(|version| FsInfo {
                            version,
                            kind: legacy_stat_kind(entry.kind),
                            size: entry.size.unwrap_or(0),
                        }),
                    })
                    .collect()
            })
            .map_err(FsError::from)
    }

    fn read_text(&self, target: &FsTarget) -> FsResult<String> {
        self.read_text(target, None).map_err(FsError::from)
    }

    fn read_bytes(&self, target: &FsTarget, max_bytes: u64) -> FsResult<Vec<u8>> {
        self.read_bytes(target, max_bytes, None)
            .map_err(FsError::from)
    }

    fn write_text(
        &self,
        target: &FsTarget,
        text: &str,
        intent: Option<WriteIntent<'_>>,
    ) -> FsResult<WriteOutcome> {
        self.write_text(target, text, intent, None, None)
            .map(|outcome| WriteOutcome {
                created: matches!(outcome.operation, WriteOperation::Create),
                version: outcome.version,
                before: outcome.before,
                after: outcome.after,
            })
            .map_err(FsError::from)
    }

    fn edit_text(
        &self,
        target: &FsTarget,
        request: EditRequest<'_>,
        expected: Option<&FsVersion>,
    ) -> FsResult<EditOutcome> {
        self.edit_text(target, request, expected, None, None)
            .map_err(FsError::from)
    }
}

fn execution_policy_from_static_policy(policy: &Policy) -> SshFsResult<ExecutionPolicy> {
    let workspace_root = path_string(&policy.workspace_root, "policy.workspaceRoot")?;
    let roots = policy
        .additional_writable_roots
        .iter()
        .map(|root| path_string(root, "policy.additionalWritableRoots"))
        .collect::<SshFsResult<Vec<_>>>()?;
    Ok(ExecutionPolicy {
        mode: policy.mode,
        workspace_root,
        additional_writable_roots: (!roots.is_empty()).then_some(roots),
        session_id: None,
    })
}

fn legacy_stat_kind(kind: StatKind) -> EntryKind {
    match kind {
        StatKind::File => EntryKind::File,
        StatKind::Directory => EntryKind::Directory,
        StatKind::Other => EntryKind::Other,
    }
}

fn legacy_path_kind(kind: PathKind) -> EntryKind {
    match kind {
        PathKind::File => EntryKind::File,
        PathKind::Directory => EntryKind::Directory,
        PathKind::Symlink => EntryKind::Symlink,
        PathKind::Other => EntryKind::Other,
    }
}

fn path_string(value: &Path, subject: &str) -> SshFsResult<String> {
    value
        .to_str()
        .filter(|value| !value.contains('\0'))
        .map(str::to_owned)
        .ok_or_else(|| protocol(subject, "expected a UTF-8 path without NUL"))
}

fn wire_target(value: &FsTarget) -> SshFsResult<Value> {
    let key = path_string(&value.key, "target.targetKey")?;
    if !key.starts_with('/') {
        return Err(protocol("target", "expected an absolute POSIX path"));
    }
    Ok(json!({
        "targetKey": key,
        "displayPath": path_string(&value.display_path, "target.displayPath")?,
    }))
}

fn protocol(method: &str, detail: impl fmt::Display) -> SshFsError {
    SshFsError::new(
        RemoteFsErrorCode::IoError,
        format!("invalid SSH filesystem response for {method}: {detail}"),
    )
}

fn write_intent_value(intent: WriteIntent<'_>) -> Value {
    match intent {
        WriteIntent::CreateIfAbsent => json!({ "kind": "createIfAbsent" }),
        WriteIntent::ReplaceIfVersion(version) => json!({
            "kind": "replaceIfVersion",
            "version": version.0,
        }),
    }
}

fn move_options_value(options: MoveOptions<'_>) -> SshFsResult<Value> {
    let mut value = json!({});
    if let Some(hunks) = options.hunks {
        value["hunks"] =
            serde_json::to_value(hunks).map_err(|error| protocol("move.options", error))?;
    }
    if let Some(expected) = options.expected_source {
        value["expectedSource"] = json!({ "version": expected.0 });
    }
    if let Some(expected) = options.expected_destination {
        value["expectedDestination"] = write_intent_value(expected);
    }
    Ok(value)
}

fn decode_bounded_base64(method: &str, encoded: &str, max_bytes: u64) -> SshFsResult<Vec<u8>> {
    let max_encoded = max_bytes.div_ceil(3).saturating_mul(4);
    if encoded.len() as u64 > max_encoded {
        return Err(SshFsError::new(
            RemoteFsErrorCode::TooLarge,
            "remote read exceeded the byte limit",
        ));
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|error| protocol(method, error))?;
    if bytes.len() as u64 > max_bytes {
        return Err(SshFsError::new(
            RemoteFsErrorCode::TooLarge,
            "remote read exceeded the byte limit",
        ));
    }
    Ok(bytes)
}

/// Match the POSIX absolute-path normalization performed by Node's
/// `pathToFileURL`: duplicate slashes and dot segments resolve away, while a
/// trailing slash remains significant in the resulting URL pathname.
fn normalize_file_url_path(path: &str) -> String {
    let trailing = path.len() > 1 && path.ends_with('/');
    let components = posix_components(path);
    let mut normalized = if components.is_empty() {
        "/".into()
    } else {
        format!("/{}", components.join("/"))
    };
    if trailing && normalized != "/" {
        normalized.push('/');
    }
    normalized
}

fn encode_file_url_path(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.as_bytes() {
        let plain = matches!(
            byte,
            b'a'..=b'z'
                | b'A'..=b'Z'
                | b'0'..=b'9'
                | b'-'
                | b'.'
                | b'_'
                | b'!'
                | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'@'
                | b'/'
        );
        if plain {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn posix_components(path: &str) -> Vec<&str> {
    let mut components = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            component => components.push(component),
        }
    }
    components
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ssh_ssh_helper_runtime::units::u106c::RemoteError;
    use dsh_subprocess_subprocess::{RunningProcess, SpawnSpec, units::u111c::InteractiveChild};
    use serde_json::json;
    use std::collections::VecDeque;
    use std::io;

    const STREAM_ID: &str = "00000000-0000-4000-8000-000000000001";

    struct Fixture {
        responses: Mutex<VecDeque<Result<Value, RemoteError>>>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl Fixture {
        fn new(responses: Vec<Result<Value, RemoteError>>) -> Self {
            Self {
                responses: Mutex::new(responses.into()),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<(String, Value)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Transport for Fixture {
        fn request(&self, method: &'static str, params: Value) -> Result<Value, RemoteError> {
            self.calls.lock().unwrap().push((method.into(), params));
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("fixture response missing")
        }

        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            unreachable!()
        }

        fn spawn_interactive(&self, _: SpawnSpec) -> io::Result<InteractiveChild> {
            unreachable!()
        }
    }

    fn policy() -> Policy {
        Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: "/remote/work".into(),
            additional_writable_roots: Vec::new(),
        }
    }

    fn target() -> FsTarget {
        FsTarget {
            key: "/remote/work/file.txt".into(),
            display_path: "file.txt".into(),
        }
    }

    struct DynamicPolicy {
        policy: Mutex<ExecutionPolicy>,
        resolves: Mutex<usize>,
    }

    impl DynamicPolicy {
        fn new(policy: ExecutionPolicy) -> Self {
            Self {
                policy: Mutex::new(policy),
                resolves: Mutex::new(0),
            }
        }
    }

    impl SandboxPolicyProvider for DynamicPolicy {
        fn default_mode(&self) -> SandboxMode {
            SandboxMode::ReadOnly
        }

        fn resolve_execution_policy(&self) -> SshFsResult<ExecutionPolicy> {
            *self.resolves.lock().unwrap() += 1;
            Ok(self.policy.lock().unwrap().clone())
        }
    }

    fn make_target(path: &str) -> FsTarget {
        FsTarget {
            key: path.into(),
            display_path: path.into(),
        }
    }

    #[test]
    fn preserves_posix_identity_file_urls_and_containment() {
        let fs = RemoteFileSystem::new(Arc::new(Fixture::new(Vec::new())), policy());
        for (name, encoded) in [
            ("literal%20name.ts", "literal%2520name.ts"),
            ("back\\slash.ts", "back%5Cslash.ts"),
            ("line\nfeed.ts", "line%0Afeed.ts"),
            ("file #?.txt", "file%20%23%3F.txt"),
            ("tilde~.txt", "tilde%7E.txt"),
        ] {
            let target = make_target(&format!("/remote/work/{name}"));
            assert_eq!(
                fs.file_url(&target),
                format!("file:///remote/work/{encoded}")
            );
        }
        assert_eq!(
            fs.file_url(&make_target("/remote//work/./literal/../file/")),
            "file:///remote/work/file/"
        );
        let root = make_target("/remote/work");
        assert!(fs.contains(&root, &root));
        assert!(fs.contains(&root, &target()));
        assert!(!fs.contains(&root, &make_target("/remote/work-other/file")));
        assert!(!fs.contains(&root, &make_target("/remote")));
        assert!(!fs.contains(&root, &make_target("/outside/file")));
        assert_eq!(
            fs.process_path_from_host_path("/host/private/bootstrap.js"),
            None
        );
        assert_eq!(fs.sandbox_mode(), SandboxMode::ReadOnly);
    }

    #[test]
    fn resolve_preserves_remote_identity_and_forwards_cwd_spelling() {
        let fixture = Arc::new(Fixture::new(vec![Ok(json!({
            "targetKey": "/remote/physical/file #?.txt",
            "displayPath": "link/../file #?.txt",
        }))]));
        let fs = RemoteFileSystem::new(fixture.clone(), policy());
        let resolved = fs
            .resolve("link/../file #?.txt", Some("/remote/work"), None)
            .unwrap();
        assert_eq!(fs.process_path(&resolved), "/remote/physical/file #?.txt");
        assert_eq!(
            fixture.calls(),
            [(
                "fs.resolve".into(),
                json!({"path":"link/../file #?.txt","cwd":"/remote/work"}),
            )]
        );
    }

    #[test]
    fn preserves_metadata_entries_binary_reads_and_byte_ranges() {
        let entry_target = json!({"targetKey":"/remote/work/file.txt","displayPath":"file.txt"});
        let fixture = Arc::new(Fixture::new(vec![
            Ok(json!({"version":"v1","type":"file","size":7})),
            Ok(Value::Null),
            Ok(json!({"version":"link-v1","type":"symlink","size":8})),
            Ok(Value::Null),
            Ok(json!([{
                "name":"file.txt","type":"file","target":entry_target,"version":"v1","size":7,
            }])),
            Ok(json!("remote text")),
            Ok(json!("AP+ACg==")),
            Ok(json!("/4A=")),
        ]));
        let fs = RemoteFileSystem::new(fixture.clone(), policy());
        let target = target();

        let info = fs.stat(&target, None).unwrap().unwrap();
        assert_eq!(info.version.0, "v1");
        assert_eq!(info.kind, StatKind::File);
        assert_eq!(info.size, Some(7));
        assert!(fs.stat(&target, None).unwrap().is_none());
        let link = fs
            .lstat("link", Some("/remote/work"), None)
            .unwrap()
            .unwrap();
        assert_eq!(link.kind, PathKind::Symlink);
        assert_eq!(link.size, Some(8));
        assert!(fs.lstat("missing", None, None).unwrap().is_none());
        let entries = fs.list_dir(&target, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "file.txt");
        assert_eq!(entries[0].kind, StatKind::File);
        assert_eq!(entries[0].version.as_ref().unwrap().0, "v1");
        assert_eq!(entries[0].size, Some(7));
        assert_eq!(fs.read_text(&target, None).unwrap(), "remote text");
        assert_eq!(fs.read_bytes(&target, 64, None).unwrap(), [0, 255, 128, 10]);
        assert_eq!(
            fs.read_byte_range(
                &target,
                ByteRange {
                    offset: 1,
                    length: 2,
                },
                None,
            )
            .unwrap(),
            [255, 128]
        );

        let calls = fixture.calls();
        assert_eq!(
            calls[2],
            (
                "fs.lstat".into(),
                json!({"path":"link","cwd":"/remote/work"}),
            )
        );
        assert_eq!(
            calls[6],
            (
                "fs.readBytes".into(),
                json!({"target":{"targetKey":"/remote/work/file.txt","displayPath":"file.txt"},"maxBytes":64}),
            )
        );
        assert_eq!(
            calls[7],
            (
                "fs.readRange".into(),
                json!({"target":{"targetKey":"/remote/work/file.txt","displayPath":"file.txt"},"offset":1,"length":2}),
            )
        );
    }

    #[test]
    fn default_mutation_policy_is_forwarded_without_empty_optional_roots() {
        let fixture = Arc::new(Fixture::new(vec![
            Ok(json!({"operation":"create","version":"v1","before":null,"after":"new"})),
            Ok(json!({"version":"v2","before":"new","after":"next"})),
        ]));
        let fs = RemoteFileSystem::new(fixture.clone(), policy());
        let target = target();
        fs.write_text(
            &target,
            "new",
            Some(WriteIntent::CreateIfAbsent),
            None,
            None,
        )
        .unwrap();
        fs.edit_text(
            &target,
            EditRequest {
                old: "new",
                new: "next",
                replace_all: true,
            },
            None,
            None,
            None,
        )
        .unwrap();
        for (_, params) in fixture.calls() {
            assert_eq!(
                params["policy"],
                json!({"mode":"read-only","workspaceRoot":"/remote/work"})
            );
        }
    }

    #[test]
    fn resolves_default_policy_afresh_for_every_mutation() {
        let fixture = Arc::new(Fixture::new(vec![
            Ok(json!({"operation":"update","version":"v1","before":"old","after":"one"})),
            Ok(json!({"operation":"update","version":"v2","before":"one","after":"two"})),
        ]));
        let mut first = ExecutionPolicy::new(SandboxMode::WorkspaceWrite, "/remote/first");
        first.additional_writable_roots = Some(vec!["/remote/shared".into()]);
        first.session_id = Some("session-one".into());
        let dynamic = Arc::new(DynamicPolicy::new(first));
        let fs = RemoteFileSystem::with_sandbox_policy_provider(fixture.clone(), dynamic.clone());
        fs.write_text(&target(), "one", None, None, None).unwrap();
        *dynamic.policy.lock().unwrap() =
            ExecutionPolicy::new(SandboxMode::ReadOnly, "/remote/second");
        fs.write_text(&target(), "two", None, None, None).unwrap();

        let calls = fixture.calls();
        assert_eq!(
            calls[0].1["policy"],
            json!({
                "mode":"workspace-write",
                "workspaceRoot":"/remote/first",
                "additionalWritableRoots":["/remote/shared"],
                "sessionId":"session-one",
            })
        );
        assert_eq!(
            calls[1].1["policy"],
            json!({"mode":"read-only","workspaceRoot":"/remote/second"})
        );
        assert_eq!(*dynamic.resolves.lock().unwrap(), 2);
    }

    #[test]
    fn forwards_all_mutation_guards_policies_and_preserves_results() {
        let written = json!({"operation":"update","version":"v2","before":"old","after":"new"});
        let edited = json!({"version":"v3","before":"new","after":"next"});
        let deleted = json!({"before":"old"});
        let moved = json!({
            "sourceBefore":"source before patch\n",
            "destination":{"operation":"create","version":"v4","before":null,"after":"new"},
            "sourceDeleted":false,
            "sourceFailure":{"code":"FS_PERMISSION_DENIED","message":"cannot delete source"},
        });
        let fixture = Arc::new(Fixture::new(vec![
            Ok(written),
            Ok(edited.clone()),
            Ok(edited),
            Ok(deleted),
            Ok(moved),
        ]));
        let fs = RemoteFileSystem::new(fixture.clone(), policy());
        let target = target();
        let destination = make_target("/remote/work/new.txt");
        let version1 = FsVersion("v1".into());
        let version2 = FsVersion("v2".into());
        let explicit = ExecutionPolicy::new(SandboxMode::WorkspaceWrite, "/remote/link/..");
        let hunks = vec![PatchHunk {
            line_number: 3,
            context: Some("anchor".into()),
            old_lines: vec!["old".into()],
            new_lines: vec!["new".into()],
            is_end_of_file: false,
        }];

        let write = fs
            .write_text(
                &target,
                "new",
                Some(WriteIntent::ReplaceIfVersion(&version1)),
                None,
                Some(&explicit),
            )
            .unwrap();
        assert_eq!(write.operation, WriteOperation::Update);
        fs.edit_text(
            &target,
            EditRequest {
                old: "new",
                new: "next",
                replace_all: false,
            },
            Some(&version2),
            None,
            Some(&explicit),
        )
        .unwrap();
        fs.patch_text(&target, &hunks, Some(&version1), None, Some(&explicit))
            .unwrap();
        let delete = fs
            .delete_file(&target, Some(&version1), None, Some(&explicit))
            .unwrap();
        assert_eq!(delete.before.as_deref(), Some("old"));
        let outcome = fs
            .move_file(
                &target,
                &destination,
                MoveOptions {
                    hunks: Some(&hunks),
                    expected_source: Some(&version1),
                    expected_destination: Some(WriteIntent::CreateIfAbsent),
                },
                None,
                Some(&explicit),
            )
            .unwrap();
        assert!(matches!(
            outcome,
            MoveOutcome::SourceRetained {
                source_failure: MoveSourceFailure {
                    code: RemoteFsErrorCode::PermissionDenied,
                    ..
                },
                ..
            }
        ));

        let policy_json = json!({"mode":"workspace-write","workspaceRoot":"/remote/link/.."});
        let expected_wire_target =
            json!({"targetKey":"/remote/work/file.txt","displayPath":"file.txt"});
        let expected_hunks = json!([{
            "lineNumber":3,"context":"anchor","oldLines":["old"],"newLines":["new"],"isEndOfFile":false,
        }]);
        let calls = fixture.calls();
        assert_eq!(calls[0].0, "fs.write");
        assert_eq!(
            calls[0].1,
            json!({
                "target":expected_wire_target,"content":"new",
                "expected":{"kind":"replaceIfVersion","version":"v1"},"policy":policy_json,
            })
        );
        assert_eq!(calls[1].0, "fs.edit");
        assert_eq!(calls[1].1["expected"], json!({"version":"v2"}));
        assert_eq!(calls[2].0, "fs.patch");
        assert_eq!(calls[2].1["hunks"], expected_hunks);
        assert_eq!(calls[3].0, "fs.delete");
        assert_eq!(calls[4].0, "fs.move");
        assert_eq!(calls[4].1["source"], expected_wire_target);
        assert_eq!(
            calls[4].1["destination"],
            json!({"targetKey":"/remote/work/new.txt","displayPath":"/remote/work/new.txt"})
        );
        assert_eq!(
            calls[4].1["options"],
            json!({
                "hunks":expected_hunks,
                "expectedSource":{"version":"v1"},
                "expectedDestination":{"kind":"createIfAbsent"},
            })
        );
    }

    #[test]
    fn pulls_text_to_completion_without_close_and_closes_after_early_drop() {
        let complete = Arc::new(Fixture::new(vec![
            Ok(json!(STREAM_ID)),
            Ok(json!({"done":false,"value":""})),
            Ok(json!({"done":false,"value":"first"})),
            Ok(json!({"done":true,"value":"last"})),
        ]));
        let fs = RemoteFileSystem::new(complete.clone(), policy());
        let chunks = fs
            .stream_text(&target(), None)
            .unwrap()
            .collect::<SshFsResult<Vec<_>>>()
            .unwrap();
        assert_eq!(chunks, ["first", "last"]);
        assert_eq!(
            complete
                .calls()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["fs.stream", "fs.next", "fs.next", "fs.next"]
        );

        let early = Arc::new(Fixture::new(vec![
            Ok(json!(STREAM_ID)),
            Ok(json!({"done":false,"value":"first"})),
            Ok(Value::Null),
        ]));
        let fs = RemoteFileSystem::new(early.clone(), policy());
        {
            let mut stream = fs.stream_text(&target(), None).unwrap();
            assert_eq!(stream.next().unwrap().unwrap(), "first");
        }
        assert_eq!(
            early
                .calls()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["fs.stream", "fs.next", "fs.streamClose"]
        );
    }

    #[test]
    fn closes_stream_after_malformed_pull_and_honors_cancellation_between_pulls() {
        let malformed = Arc::new(Fixture::new(vec![
            Ok(json!(STREAM_ID)),
            Ok(json!({"done":false,"value":1})),
            Ok(Value::Null),
        ]));
        let fs = RemoteFileSystem::new(malformed.clone(), policy());
        let mut stream = fs.stream_text(&target(), None).unwrap();
        assert_eq!(
            stream.next().unwrap().unwrap_err().code,
            RemoteFsErrorCode::IoError
        );
        assert_eq!(malformed.calls().last().unwrap().0, "fs.streamClose");

        let cancelled = Arc::new(Fixture::new(vec![
            Ok(json!(STREAM_ID)),
            Ok(json!({"done":false,"value":"first"})),
            Ok(Value::Null),
        ]));
        let fs = RemoteFileSystem::new(cancelled.clone(), policy());
        let controller = AbortController::new();
        let signal = controller.signal();
        let mut stream = fs.stream_text(&target(), Some(&signal)).unwrap();
        assert_eq!(stream.next().unwrap().unwrap(), "first");
        controller.abort_with_reason("cancel text stream");
        let error = stream.next().unwrap().unwrap_err();
        assert_eq!(error.code, RemoteFsErrorCode::Aborted);
        assert_eq!(error.to_string(), "cancel text stream");
        assert_eq!(cancelled.calls().last().unwrap().0, "fs.streamClose");
    }

    #[test]
    fn preserves_extended_remote_error_codes_and_rejects_unrecognized_codes_as_io() {
        for (wire, expected) in [
            ("FS_PATCH_MISMATCH", RemoteFsErrorCode::PatchMismatch),
            ("FS_SAME_TARGET", RemoteFsErrorCode::SameTarget),
            ("FS_ABORTED", RemoteFsErrorCode::Aborted),
            ("FS_ALREADY_EXISTS", RemoteFsErrorCode::AlreadyExists),
        ] {
            let fixture = Arc::new(Fixture::new(vec![Err(RemoteError {
                code: Some(wire.into()),
                message: "rejected".into(),
            })]));
            let fs = RemoteFileSystem::new(fixture, policy());
            let error = fs.patch_text(&target(), &[], None, None, None).unwrap_err();
            assert_eq!(error.code, expected);
            assert_eq!(error.to_string(), "rejected");
        }
        let fixture = Arc::new(Fixture::new(vec![Err(RemoteError {
            code: Some("OTHER_ERROR".into()),
            message: "unrecognized failure".into(),
        })]));
        let fs = RemoteFileSystem::new(fixture, policy());
        assert_eq!(
            fs.read_text(&target(), None).unwrap_err().code,
            RemoteFsErrorCode::IoError
        );
    }

    #[test]
    fn pre_cancelled_request_crosses_service_boundary_and_settles_aborted() {
        let fixture = Arc::new(Fixture::new(vec![Ok(json!("unread"))]));
        let fs = RemoteFileSystem::new(fixture.clone(), policy());
        let controller = AbortController::new();
        let signal = controller.signal();
        controller.abort_with_reason("caller cancelled");
        let error = fs.read_text(&target(), Some(&signal)).unwrap_err();
        assert_eq!(error.code, RemoteFsErrorCode::Aborted);
        assert_eq!(error.to_string(), "caller cancelled");
        assert_eq!(fixture.calls().len(), 1);
    }

    #[test]
    fn rejects_malformed_targets_and_move_outcomes() {
        for raw in [
            Value::Null,
            json!({"targetKey":"relative","displayPath":"file"}),
            json!({"targetKey":"/remote/file","displayPath":1}),
        ] {
            let fixture = Arc::new(Fixture::new(vec![Ok(raw)]));
            let fs = RemoteFileSystem::new(fixture, policy());
            assert!(fs.resolve("file", None, None).is_err());
        }
        for raw in [
            json!({"destination":{"operation":"create","version":"v","before":null,"after":""},"sourceDeleted":false}),
            json!({
                "destination":{"operation":"create","version":"v","before":null,"after":""},
                "sourceBefore":"",
                "sourceDeleted":false,
                "sourceFailure":{"code":"INVALID","message":"bad"},
            }),
        ] {
            let fixture = Arc::new(Fixture::new(vec![Ok(raw)]));
            let fs = RemoteFileSystem::new(fixture, policy());
            assert_eq!(
                fs.move_file(&target(), &target(), MoveOptions::default(), None, None)
                    .unwrap_err()
                    .code,
                RemoteFsErrorCode::IoError
            );
        }
    }

    #[test]
    fn bounded_binary_reads_and_legacy_trait_behavior_are_preserved() {
        let fixture = Arc::new(Fixture::new(vec![
            Ok(json!("YWJj")),
            Ok(json!("YWJj")),
            Ok(json!({"version":"v1","type":"symlink","size":8})),
        ]));
        let fs = RemoteFileSystem::new(fixture, policy());
        let target = target();
        assert_eq!(fs.read_bytes(&target, 3, None).unwrap(), b"abc");
        assert_eq!(
            fs.read_bytes(&target, 2, None).unwrap_err().code,
            RemoteFsErrorCode::TooLarge
        );
        let info = FileSystem::lstat(&fs, Path::new("link")).unwrap().unwrap();
        assert_eq!(info.kind, EntryKind::Symlink);
        assert_eq!(info.size, 8);
    }
}
