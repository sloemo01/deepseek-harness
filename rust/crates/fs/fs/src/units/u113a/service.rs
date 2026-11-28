//! The filesystem Service Definition contract mirroring
//! `packages/fs/fs/src/index.ts`: stable target identity, process paths and
//! file URIs, containment, text reads, decoding bounds, atomic mutations,
//! patch application, delete, move, and optional watcher support.
//!
//! The crate-root `FileSystem` trait is the original synchronous subset the
//! first local backend implemented. This trait is the complete asynchronous
//! surface the TypeScript abstract service exposes; cancellation tokens take
//! the role of `AbortSignal`. The per-call sandbox policy and patch-hunk
//! shapes mirror their owning crates pending dependency-edge integration
//! (see the lane's migration notes).

use crate::units::u113a::vocabulary::{DeleteOutcome, MoveOutcome};
use crate::{
    DirEntry, EditOutcome, EditRequest, FsError, FsErrorCode, FsInfo, FsResult, FsTarget,
    FsVersion, WriteIntent, WriteOutcome,
};
use async_trait::async_trait;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use tokio_util::sync::CancellationToken;

/// The file-effect mode a sandboxing backend enforces on mutations by
/// default — mirrors `SandboxMode` from `@deepseek-ai/dsh-sandbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

impl SandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }
}

/// The per-call mode and workspace root a mutation runs under — mirrors
/// `SandboxExecutionPolicy` from `@deepseek-ai/dsh-sandbox`. A sandboxing
/// backend fences the operation by it; the bare backend ignores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
    pub session_id: Option<String>,
}

/// One contiguous update — mirrors `PatchHunk` from
/// `@deepseek-ai/dsh-fs-patch` so the service contract does not depend on
/// the patch parser's crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchHunk {
    /// One-based input line containing the marker or first implicit hunk line.
    pub line_number: usize,
    /// Text following `@@ `, used as a search anchor by the text matcher.
    pub context: Option<String>,
    /// Context and removed lines, without patch prefixes or line endings.
    pub old_lines: Vec<String>,
    /// Context and added lines, without patch prefixes or line endings.
    pub new_lines: Vec<String>,
    /// Whether `*** End of File` follows this hunk.
    pub is_end_of_file: bool,
}

/// Options of a move: optional hunks applied to the source text before
/// publication and the source/destination guards; an omitted guard is
/// unconditional.
#[derive(Debug, Clone, Default)]
pub struct MoveOptions {
    pub hunks: Option<Vec<PatchHunk>>,
    pub expected_source: Option<FsVersion>,
    pub expected_destination: Option<OwnedWriteIntent>,
}

/// Owned form of the guarded write intent for use across asynchronous
/// boundaries. `CreateIfAbsent` rejects an existing target with
/// `FS_NOT_OBSERVED`; `ReplaceIfVersion` rejects absence or mismatch with
/// `FS_STALE_VERSION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedWriteIntent {
    CreateIfAbsent,
    ReplaceIfVersion(FsVersion),
}

impl OwnedWriteIntent {
    /// Borrow this intent in the crate-root representation.
    pub fn as_write_intent(&self) -> WriteIntent<'_> {
        match self {
            Self::CreateIfAbsent => WriteIntent::CreateIfAbsent,
            Self::ReplaceIfVersion(version) => WriteIntent::ReplaceIfVersion(version),
        }
    }
}

/// Pull-based decoded text stream with the same text semantics as
/// `read_text`: the backend owns cross-chunk UTF-8 decoding and binary
/// rejection so the policy layer never touches raw bytes. `Ok(None)` ends
/// the stream.
#[async_trait]
pub trait TextChunkStream: Send {
    async fn next_chunk(&mut self) -> FsResult<Option<String>>;
}

/// Asynchronous close of an initialized watcher — the promise the
/// TypeScript `watch` contract resolves to.
pub type WatchClose = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

/// Invalidation callback for `watch`; errors can be reported during or after
/// initialization.
pub type WatchChanged = Box<dyn FnMut(Option<WatchError>) + Send>;

/// Watcher error report — a filesystem failure or an unstructured watcher
/// diagnostic, mirroring the untyped `Error` the TypeScript callback carries.
#[derive(Debug)]
pub enum WatchError {
    Fs(FsError),
    Message(String),
}

/// Abstract filesystem provider. Targets must preserve identity across
/// aliases; reads expose regular UTF-8 text or typed errors, listings are
/// stable and content-free, and single-file publication is atomic. Moves can
/// retain their source after publishing the destination. Optional guards add
/// stale protection without changing the unguarded provider contract.
#[async_trait]
pub trait FileSystem: Send + Sync {
    /// The sandbox mode this backend enforces on mutations BY DEFAULT, or
    /// `None` when it does not confine at all. The base provider and the bare
    /// local backend report `None`; a sandboxing backend overrides it with the
    /// deployment default.
    fn sandbox_mode(&self) -> Option<SandboxMode> {
        None
    }

    /// Resolve a model/plugin-supplied path into a stable [`FsTarget`].
    /// Relative paths resolve against `cwd`; the same file yields the same
    /// target key.
    async fn resolve(
        &self,
        path: &Path,
        cwd: Option<&Path>,
        cancel: &CancellationToken,
    ) -> FsResult<FsTarget>;

    /// The canonical absolute path a subprocess in this filesystem's
    /// execution world can open. Deliberately separate from the opaque target
    /// key: consumers may pass this value to another OS capability but must
    /// continue treating the target key as opaque.
    fn process_path(&self, target: &FsTarget) -> PathBuf;

    /// Map an absolute path from the harness host into this filesystem's
    /// execution world when both paths identify the same file. The base
    /// provider exposes no mapping.
    fn process_path_from_host_path(&self, host_path: &Path) -> Option<PathBuf> {
        let _ = host_path;
        None
    }

    /// The canonical `file:` URI for a target in this filesystem's execution
    /// world. Backends own URI encoding because the host platform may differ
    /// from the execution platform.
    fn file_url(&self, target: &FsTarget) -> String;

    /// Canonical containment without exposing or parsing backend target
    /// keys: true when `child` is `parent` or a descendant of it. Both
    /// targets must come from this provider.
    fn contains(&self, parent: &FsTarget, child: &FsTarget) -> bool;

    /// Target metadata, or `None` when the target does not exist. Metadata
    /// only, never content.
    async fn stat(&self, target: &FsTarget, cancel: &CancellationToken)
    -> FsResult<Option<FsInfo>>;

    /// Path metadata without following the final path component when it is a
    /// symbolic link. `cwd` follows `resolve`'s rules; `None` means the path
    /// is absent.
    async fn lstat(
        &self,
        path: &Path,
        cwd: Option<&Path>,
        cancel: &CancellationToken,
    ) -> FsResult<Option<FsInfo>>;

    /// Read the whole regular text file as a single decoded string.
    async fn read_text(&self, target: &FsTarget, cancel: &CancellationToken) -> FsResult<String>;

    /// Stream the whole regular text file as decoded text chunks (same text
    /// semantics as `read_text`, for large files).
    async fn stream_text(
        &self,
        target: &FsTarget,
        cancel: &CancellationToken,
    ) -> FsResult<Box<dyn TextChunkStream>>;

    /// Read the whole regular file as raw bytes with no decoding or binary
    /// rejection. A target known or discovered to exceed `max_bytes` fails
    /// with `FS_TOO_LARGE` instead of returning a truncated result.
    async fn read_bytes(
        &self,
        target: &FsTarget,
        cancel: &CancellationToken,
        max_bytes: u64,
    ) -> FsResult<Vec<u8>>;

    /// Read the bytes at `[offset, offset + length)`, shorter when the file
    /// ends inside the window and empty when `offset` lies at or past its
    /// end. The window is the bound, not the file: at most `length` bytes of
    /// content are transferred.
    async fn read_byte_range(
        &self,
        target: &FsTarget,
        offset: u64,
        length: u64,
        cancel: &CancellationToken,
    ) -> FsResult<Vec<u8>>;

    /// List direct children of a directory in stable name order — resolved
    /// child targets plus cheap metadata only; never file contents.
    async fn list_dir(
        &self,
        target: &FsTarget,
        cancel: &CancellationToken,
    ) -> FsResult<Vec<DirEntry>>;

    /// Atomically create or replace UTF-8 text. `expected` guards intent and
    /// staleness; omission allows unconditional overwrite.
    async fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        expected: Option<WriteIntent<'_>>,
        cancel: &CancellationToken,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> FsResult<WriteOutcome>;

    /// Atomically edit literal text. When supplied, the version guard is
    /// checked before matching so stale content reports `FS_STALE_VERSION`;
    /// omission edits the current content without a freshness precondition.
    async fn edit_text(
        &self,
        target: &FsTarget,
        edit: EditRequest<'_>,
        expected: Option<&FsVersion>,
        cancel: &CancellationToken,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> FsResult<EditOutcome>;

    /// Atomically apply parsed hunks to the LF-normalized text and restore
    /// the stored line-ending style. A missing or stale target reports
    /// `FS_STALE_VERSION`; an unmatched hunk reports `FS_PATCH_MISMATCH`.
    async fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[PatchHunk],
        expected: Option<&FsVersion>,
        cancel: &CancellationToken,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> FsResult<EditOutcome>;

    /// Remove a regular file. A missing or stale target reports
    /// `FS_STALE_VERSION`; a directory or other non-file reports
    /// `FS_NOT_REGULAR_FILE`.
    async fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&FsVersion>,
        cancel: &CancellationToken,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> FsResult<DeleteOutcome>;

    /// Publish the source text, optionally patched, at the destination, then
    /// remove the source. Identical targets report `FS_SAME_TARGET`; the
    /// source guard follows `patch_text` and the destination guard follows
    /// `write_text`. A published destination with a retained source is a
    /// final outcome reported through the retained arm.
    async fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        options: MoveOptions,
        cancel: &CancellationToken,
        sandbox_policy: Option<&ExecutionPolicy>,
    ) -> FsResult<MoveOutcome>;

    /// Observe one file or a directory's direct entries in this provider's
    /// execution world. Resolves once observation is active, with an
    /// asynchronous close. The base provider does not support watching and
    /// rejects with `FS_IO_ERROR`, matching the TypeScript default.
    async fn watch(
        &self,
        target: &FsTarget,
        changed: WatchChanged,
        cancel: &CancellationToken,
    ) -> FsResult<WatchClose> {
        let _ = target;
        let _ = changed;
        if cancel.is_cancelled() {
            // `signal.throwIfAborted()` in the TypeScript default: a
            // pre-aborted initialization fails before the unsupported error.
            // The crate-root error enum cannot yet carry `FS_ABORTED`; see
            // the lane's integration notes.
            return Err(FsError::new(FsErrorCode::IoError, "aborted"));
        }
        Err(FsError::new(
            FsErrorCode::IoError,
            "Filesystem watching is not supported by this provider.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Unsupported;

    #[async_trait]
    impl FileSystem for Unsupported {
        async fn resolve(
            &self,
            _path: &Path,
            _cwd: Option<&Path>,
            _cancel: &CancellationToken,
        ) -> FsResult<FsTarget> {
            unreachable!()
        }

        fn process_path(&self, target: &FsTarget) -> PathBuf {
            target.display_path.clone()
        }

        fn file_url(&self, target: &FsTarget) -> String {
            format!("file://{}", target.display_path.display())
        }

        fn contains(&self, parent: &FsTarget, child: &FsTarget) -> bool {
            child.key.starts_with(&parent.key)
        }

        async fn stat(
            &self,
            _target: &FsTarget,
            _cancel: &CancellationToken,
        ) -> FsResult<Option<FsInfo>> {
            unreachable!()
        }

        async fn lstat(
            &self,
            _path: &Path,
            _cwd: Option<&Path>,
            _cancel: &CancellationToken,
        ) -> FsResult<Option<FsInfo>> {
            unreachable!()
        }

        async fn read_text(
            &self,
            _target: &FsTarget,
            _cancel: &CancellationToken,
        ) -> FsResult<String> {
            unreachable!()
        }

        async fn stream_text(
            &self,
            _target: &FsTarget,
            _cancel: &CancellationToken,
        ) -> FsResult<Box<dyn TextChunkStream>> {
            unreachable!()
        }

        async fn read_bytes(
            &self,
            _target: &FsTarget,
            _cancel: &CancellationToken,
            _max_bytes: u64,
        ) -> FsResult<Vec<u8>> {
            unreachable!()
        }

        async fn read_byte_range(
            &self,
            _target: &FsTarget,
            _offset: u64,
            _length: u64,
            _cancel: &CancellationToken,
        ) -> FsResult<Vec<u8>> {
            unreachable!()
        }

        async fn list_dir(
            &self,
            _target: &FsTarget,
            _cancel: &CancellationToken,
        ) -> FsResult<Vec<DirEntry>> {
            unreachable!()
        }

        async fn write_text(
            &self,
            _target: &FsTarget,
            _content: &str,
            _expected: Option<WriteIntent<'_>>,
            _cancel: &CancellationToken,
            _sandbox_policy: Option<&ExecutionPolicy>,
        ) -> FsResult<WriteOutcome> {
            unreachable!()
        }

        async fn edit_text(
            &self,
            _target: &FsTarget,
            _edit: EditRequest<'_>,
            _expected: Option<&FsVersion>,
            _cancel: &CancellationToken,
            _sandbox_policy: Option<&ExecutionPolicy>,
        ) -> FsResult<EditOutcome> {
            unreachable!()
        }

        async fn patch_text(
            &self,
            _target: &FsTarget,
            _hunks: &[PatchHunk],
            _expected: Option<&FsVersion>,
            _cancel: &CancellationToken,
            _sandbox_policy: Option<&ExecutionPolicy>,
        ) -> FsResult<EditOutcome> {
            unreachable!()
        }

        async fn delete_file(
            &self,
            _target: &FsTarget,
            _expected: Option<&FsVersion>,
            _cancel: &CancellationToken,
            _sandbox_policy: Option<&ExecutionPolicy>,
        ) -> FsResult<DeleteOutcome> {
            unreachable!()
        }

        async fn move_file(
            &self,
            _source: &FsTarget,
            _destination: &FsTarget,
            _options: MoveOptions,
            _cancel: &CancellationToken,
            _sandbox_policy: Option<&ExecutionPolicy>,
        ) -> FsResult<MoveOutcome> {
            unreachable!()
        }
    }

    fn target() -> FsTarget {
        FsTarget {
            key: PathBuf::from("/tmp/x"),
            display_path: PathBuf::from("/tmp/x"),
        }
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn default_watch_rejects_unsupported() {
        let provider = Unsupported;
        let error =
            block_on(provider.watch(&target(), Box::new(|_| {}), &CancellationToken::new()))
                .err()
                .unwrap();
        assert_eq!(error.code, FsErrorCode::IoError);
        assert_eq!(
            error.to_string(),
            "Filesystem watching is not supported by this provider."
        );
    }

    #[test]
    fn default_watch_aborts_before_unsupported() {
        let provider = Unsupported;
        let cancel = CancellationToken::new();
        cancel.cancel();
        let error = block_on(provider.watch(&target(), Box::new(|_| {}), &cancel))
            .err()
            .unwrap();
        assert_eq!(error.to_string(), "aborted");
    }

    #[test]
    fn base_provider_reports_no_confinement_or_host_mapping() {
        let provider = Unsupported;
        assert_eq!(provider.sandbox_mode(), None);
        assert_eq!(provider.process_path_from_host_path(Path::new("/x")), None);
    }

    #[test]
    fn sandbox_mode_strings_match_the_wire_vocabulary() {
        assert_eq!(SandboxMode::ReadOnly.as_str(), "read-only");
        assert_eq!(SandboxMode::WorkspaceWrite.as_str(), "workspace-write");
        assert_eq!(SandboxMode::DangerFullAccess.as_str(), "danger-full-access");
    }
}
