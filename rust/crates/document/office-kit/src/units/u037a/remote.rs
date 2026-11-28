//! Authorized workspace-file preview orchestration and remote-shaped failures.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

use crate::units::u037a::cancel::CancellationToken;
use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};
use crate::units::u037a::identity::office_source_key;
use crate::units::u037a::types::{
    OfficeExtension, OfficeKitPriority, OfficeKitRequest, OfficeKitResult, OfficeKitSource,
    OfficeSourceRead, RenderedDocumentBytes,
};

/// Session/workspace scope shared with workspace file authorization.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceFileScope {
    pub session_id: String,
    pub workspace_root: String,
}

/// Byte-range authorization probe.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceFileRange {
    pub offset: u64,
    pub length: u64,
}

/// Workspace file bytes and identity returned by authorization.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceFileBytes {
    pub absolute_path: String,
    pub version: String,
    pub bytes: Option<u64>,
    pub offset: u64,
    pub eof: bool,
    pub data: Vec<u8>,
}

/// Workspace file metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceFileStat {
    pub absolute_path: String,
    pub version: String,
    pub bytes: Option<u64>,
}

/// Cloneable service/access failure preserving wire code and details when present.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OfficeAccessError {
    pub code: Option<String>,
    pub message: String,
    pub details: Option<Value>,
}

impl OfficeAccessError {
    /// Create an uncoded access failure.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
            details: None,
        }
    }

    /// Create a wire-coded access failure.
    pub fn coded(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Option<Value>,
    ) -> Self {
        Self {
            code: Some(code.into()),
            message: message.into(),
            details,
        }
    }
}

impl std::fmt::Display for OfficeAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for OfficeAccessError {}

/// Workspace-file authorization seam required by Host rendering.
#[async_trait]
pub trait WorkspaceFiles: Send + Sync {
    /// Read authorized file bytes and identity.
    async fn read_bytes(
        &self,
        scope: &WorkspaceFileScope,
        path: &str,
        range: Option<WorkspaceFileRange>,
        signal: CancellationToken,
    ) -> Result<WorkspaceFileBytes, OfficeAccessError>;

    /// Read authorized file metadata.
    async fn stat(
        &self,
        scope: &WorkspaceFileScope,
        path: &str,
        signal: CancellationToken,
    ) -> Result<WorkspaceFileStat, OfficeAccessError>;
}

/// Execution-world filesystem target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FsTarget {
    pub target_key: String,
    pub display_path: String,
}

/// Filesystem metadata kind relevant to source validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FsInfoKind {
    File,
    Directory,
    Other,
}

/// Execution-world file metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FsInfo {
    pub kind: FsInfoKind,
    pub version: String,
    pub size: Option<u64>,
}

/// Execution-world filesystem seam required by Host rendering.
#[async_trait]
pub trait FileSystem: Send + Sync {
    /// Resolve an authorized Host path into an execution target.
    async fn resolve(
        &self,
        path: &str,
        signal: CancellationToken,
    ) -> Result<FsTarget, OfficeAccessError>;
    /// Stat an execution target; absence is represented by `None`.
    async fn stat(
        &self,
        target: &FsTarget,
        signal: CancellationToken,
    ) -> Result<Option<FsInfo>, OfficeAccessError>;
    /// Return the Host-process spelling of an execution target.
    fn process_path(&self, target: &FsTarget) -> String;
    /// Read bounded execution-world bytes.
    async fn read_file_bytes(
        &self,
        target: &FsTarget,
        signal: CancellationToken,
        max_bytes: u64,
    ) -> Result<Vec<u8>, OfficeAccessError>;
}

/// File-access services used by authorized rendering.
#[derive(Clone)]
pub struct OfficeFileAccess {
    pub workspace_files: Arc<dyn WorkspaceFiles>,
    pub file_system: Arc<dyn FileSystem>,
}

/// Remote-shaped rendering failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OfficeRenderError {
    /// `gateway/cancelled`; caller or provider lifetime ended.
    GatewayCancelled { cause: String },
    /// `document-render/failed` with the consumer-safe Office reason.
    DocumentRenderFailed {
        reason: OfficeKitErrorCode,
        cause: String,
    },
    /// Workspace/filesystem authorization failure preserved outside Office classification.
    Access(OfficeAccessError),
}

impl OfficeRenderError {
    /// Exact remote error code.
    pub fn code(&self) -> &str {
        match self {
            Self::GatewayCancelled { .. } => "gateway/cancelled",
            Self::DocumentRenderFailed { .. } => "document-render/failed",
            Self::Access(error) => error.code.as_deref().unwrap_or("access/failed"),
        }
    }
}

impl std::fmt::Display for OfficeRenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GatewayCancelled { .. } => f.write_str("The document preview was cancelled."),
            Self::DocumentRenderFailed { .. } => f.write_str("Office conversion failed."),
            Self::Access(error) => std::fmt::Display::fmt(error, f),
        }
    }
}
impl std::error::Error for OfficeRenderError {}

#[derive(Clone, Debug)]
enum RenderFailure {
    Office(OfficeKitError),
    Access(OfficeAccessError),
}

impl std::fmt::Display for RenderFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Office(error) => std::fmt::Display::fmt(error, f),
            Self::Access(error) => std::fmt::Display::fmt(error, f),
        }
    }
}
impl From<OfficeKitError> for RenderFailure {
    fn from(value: OfficeKitError) -> Self {
        Self::Office(value)
    }
}
impl From<OfficeAccessError> for RenderFailure {
    fn from(value: OfficeAccessError) -> Self {
        Self::Access(value)
    }
}

fn source_changed() -> OfficeKitError {
    OfficeKitError::new(OfficeKitErrorCode::SourceChanged, "The source changed.")
}

fn assert_unchanged(
    path: &str,
    version: &str,
    source: &WorkspaceFileStat,
) -> Result<(), OfficeKitError> {
    if path != source.absolute_path || version != source.version {
        Err(source_changed())
    } else {
        Ok(())
    }
}

fn extension_of(path: &str) -> Result<OfficeExtension, OfficeKitError> {
    let extension = PathBuf::from(path)
        .extension()
        .map(|part| part.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "doc" => Ok(OfficeExtension::Doc),
        "docx" => Ok(OfficeExtension::Docx),
        "xls" => Ok(OfficeExtension::Xls),
        "xlsx" => Ok(OfficeExtension::Xlsx),
        "ppt" => Ok(OfficeExtension::Ppt),
        "pptx" => Ok(OfficeExtension::Pptx),
        _ => Err(OfficeKitError::new(
            OfficeKitErrorCode::UnsupportedFormat,
            "The path must end in doc, docx, xls, xlsx, ppt, or pptx.",
        )),
    }
}

/// Implement the source-authorization and bounded-read pipeline of `OfficeKit.render`.
pub async fn render_workspace_file<F, Fut>(
    access: OfficeFileAccess,
    scope: WorkspaceFileScope,
    path: String,
    priority: OfficeKitPriority,
    signal: CancellationToken,
    convert: F,
) -> Result<RenderedDocumentBytes, OfficeRenderError>
where
    F: FnOnce(OfficeKitRequest, CancellationToken) -> Fut,
    Fut: std::future::Future<Output = Result<OfficeKitResult, OfficeKitError>>,
{
    match render_inner(access, scope, path, priority, signal.clone(), convert).await {
        Ok(result) => Ok(result),
        Err(RenderFailure::Access(error)) if !signal.is_cancelled() => {
            Err(OfficeRenderError::Access(error))
        }
        Err(RenderFailure::Office(error)) if !signal.is_cancelled() => {
            Err(OfficeRenderError::DocumentRenderFailed {
                reason: error.code(),
                cause: error.to_string(),
            })
        }
        Err(cause) => Err(OfficeRenderError::GatewayCancelled {
            cause: cause.to_string(),
        }),
    }
}

async fn render_inner<F, Fut>(
    access: OfficeFileAccess,
    scope: WorkspaceFileScope,
    path: String,
    priority: OfficeKitPriority,
    signal: CancellationToken,
    convert: F,
) -> Result<RenderedDocumentBytes, RenderFailure>
where
    F: FnOnce(OfficeKitRequest, CancellationToken) -> Fut,
    Fut: std::future::Future<Output = Result<OfficeKitResult, OfficeKitError>>,
{
    signal.throw_if_cancelled()?;
    let extension = extension_of(&path)?;
    let authorized = access
        .workspace_files
        .read_bytes(
            &scope,
            &path,
            Some(WorkspaceFileRange {
                offset: 0,
                length: 1,
            }),
            signal.clone(),
        )
        .await?;
    let source = access
        .workspace_files
        .stat(&scope, &path, signal.clone())
        .await?;
    assert_unchanged(&authorized.absolute_path, &authorized.version, &source)?;
    signal.throw_if_cancelled()?;

    let access_failures: Arc<Mutex<Vec<OfficeAccessError>>> = Arc::new(Mutex::new(Vec::new()));
    let reader_failures = Arc::clone(&access_failures);
    let read_source = source.clone();
    let read_scope = scope.clone();
    let read_path = path.clone();
    let read_access = access.clone();
    let raw_reader = Arc::new(move |upstream: CancellationToken, max_bytes: u64| {
        let read_source = read_source.clone();
        let read_scope = read_scope.clone();
        let read_path = read_path.clone();
        let read_access = read_access.clone();
        let reader_failures = Arc::clone(&reader_failures);
        Box::pin(async move {
            async fn access_error(
                failures: &Arc<Mutex<Vec<OfficeAccessError>>>,
                error: OfficeAccessError,
            ) -> RenderFailure {
                failures
                    .lock()
                    .expect("access failures poisoned")
                    .push(error.clone());
                RenderFailure::Access(error)
            }
            let target = match read_access
                .file_system
                .resolve(&read_source.absolute_path, upstream.clone())
                .await
            {
                Ok(target) => target,
                Err(error) => return Err(access_error(&reader_failures, error).await),
            };
            let info = match read_access
                .file_system
                .stat(&target, upstream.clone())
                .await
            {
                Ok(info) => info,
                Err(error) => return Err(access_error(&reader_failures, error).await),
            };
            let Some(info) = info else {
                return Err(RenderFailure::Office(source_changed()));
            };
            if info.kind != FsInfoKind::File {
                return Err(RenderFailure::Office(source_changed()));
            }
            assert_unchanged(
                &read_access.file_system.process_path(&target),
                &info.version,
                &read_source,
            )
            .map_err(RenderFailure::Office)?;
            let bytes = match read_access
                .file_system
                .read_file_bytes(&target, upstream.clone(), max_bytes)
                .await
            {
                Ok(bytes) => bytes,
                Err(cause) if cause.code.as_deref() == Some("FS_TOO_LARGE") => {
                    let current = match read_access
                        .workspace_files
                        .stat(&read_scope, &read_path, upstream.clone())
                        .await
                    {
                        Ok(current) => current,
                        Err(error) => return Err(access_error(&reader_failures, error).await),
                    };
                    assert_unchanged(&current.absolute_path, &current.version, &read_source)
                        .map_err(RenderFailure::Office)?;
                    return Err(RenderFailure::Office(OfficeKitError::with_cause(
                        OfficeKitErrorCode::InputTooLarge,
                        "The source exceeds the reserved byte capacity.",
                        cause,
                    )));
                }
                Err(error) => return Err(access_error(&reader_failures, error).await),
            };
            upstream
                .throw_if_cancelled()
                .map_err(RenderFailure::Office)?;
            let after = match read_access
                .workspace_files
                .stat(&read_scope, &read_path, upstream.clone())
                .await
            {
                Ok(after) => after,
                Err(error) => return Err(access_error(&reader_failures, error).await),
            };
            assert_unchanged(&after.absolute_path, &after.version, &read_source)
                .map_err(RenderFailure::Office)?;
            Ok(OfficeSourceRead {
                bytes,
                version: read_source.version.clone(),
            })
        }) as BoxFuture<'static, Result<OfficeSourceRead, RenderFailure>>
    });

    // Queue sources currently expose OfficeKitError. Translate through a side channel so wire
    // authorization failures remain distinguishable after the conversion callback returns.
    let reader = Arc::new(move |upstream: CancellationToken, max_bytes: u64| {
        let raw_reader = Arc::clone(&raw_reader);
        Box::pin(async move {
            raw_reader(upstream, max_bytes)
                .await
                .map_err(|failure| match failure {
                    RenderFailure::Office(error) => error,
                    RenderFailure::Access(error) => OfficeKitError::with_cause(
                        OfficeKitErrorCode::Failed,
                        "The source could not be read.",
                        error,
                    ),
                })
        }) as BoxFuture<'static, Result<OfficeSourceRead, OfficeKitError>>
    });

    let key = office_source_key(
        json!([scope.session_id, scope.workspace_root, source.absolute_path]).to_string(),
    );
    let office_source = OfficeKitSource::new(key, source.version.clone(), source.bytes, reader);
    let result = convert(
        OfficeKitRequest {
            extension,
            priority,
            source: office_source,
        },
        signal.clone(),
    )
    .await
    .map_err(|error| {
        let access = access_failures
            .lock()
            .expect("access failures poisoned")
            .first()
            .cloned();
        access.map_or(RenderFailure::Office(error), RenderFailure::Access)
    })?;
    signal.throw_if_cancelled()?;
    Ok(RenderedDocumentBytes {
        absolute_path: source.absolute_path,
        version: source.version,
        offset: 0,
        eof: true,
        bytes: result.pdf.len() as u64,
        data: result.pdf,
        missing_fonts: result.missing_fonts,
        generation: result.generation,
    })
}
