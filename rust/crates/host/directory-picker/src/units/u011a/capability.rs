//! Backend interaction shapes exposed by the directory-picker seam.

use std::any::Any;
use std::sync::Arc;

use dsh_prelude::{anyhow, async_trait};
use tokio_util::sync::CancellationToken;

use super::error::DirectoryPickerError;
use super::types::DirectoryListing;

/// The native interaction: one OS directory chooser on the host display.
///
/// `signal` is the caller/connection lifetime. Cancelling it terminates the
/// chooser. The result is the chosen absolute path, or `None` when the
/// operator cancels.
#[async_trait]
pub trait DirectoryPickerNativeCapability: Send + Sync + 'static {
    async fn pick(&self, signal: CancellationToken) -> anyhow::Result<Option<String>>;
}

/// The browse interaction: listing/creation primitives an in-app browser
/// drives one level at a time.
#[async_trait]
pub trait DirectoryPickerBrowseCapability: Send + Sync + 'static {
    /// List one directory level.
    ///
    /// `path == None` lists the home directory. Cancelling `signal` stops the
    /// scan; implementations must not let a stalled network directory outlive
    /// a disconnected caller. `path` must be fully qualified: a wire value
    /// never resolves against the host cwd or, on Windows, its current drive.
    /// A cut level reports [`DirectoryListing::truncated`].
    async fn list(
        &self,
        path: Option<String>,
        signal: Option<CancellationToken>,
    ) -> Result<DirectoryListing, DirectoryPickerError>;

    /// Create one child directory under an existing fully qualified parent.
    ///
    /// `name` is a single non-blank path segment: no separators and neither
    /// `.` nor `..`. Existing children fail with
    /// [`super::error::DirectoryPickerErrorCode::DirectoryExists`]; an
    /// unqualified parent or any other creation failure uses
    /// [`super::error::DirectoryPickerErrorCode::DirectoryCreateFailed`].
    async fn create_directory(
        &self,
        path: &str,
        name: &str,
    ) -> Result<String, DirectoryPickerError>;
}

/// Type-erased carrier for capability kinds added outside this crate.
///
/// This is the Rust analogue of the oracle's merge-extensible
/// `DirectoryPickerCapabilities` map: a backend places its trait-object or
/// concrete capability value in `object`, while consumers that do not know
/// `kind` use the documented default and hide the picking affordance. Known
/// extension consumers recover their compile-time shape with
/// [`DirectoryPickerExtensionCapability::downcast`].
#[derive(Clone)]
pub struct DirectoryPickerExtensionCapability {
    kind: Arc<str>,
    object: Arc<dyn Any + Send + Sync>,
}

impl DirectoryPickerExtensionCapability {
    pub fn new(kind: impl Into<String>, object: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            kind: Arc::from(kind.into()),
            object,
        }
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn object(&self) -> &(dyn Any + Send + Sync) {
        self.object.as_ref()
    }

    pub fn downcast<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.object.as_ref().downcast_ref()
    }
}

/// Union of interaction shapes a backend can provide.
///
/// Consumers match on the variant. `Extension` is the merge-extensible escape
/// hatch; unknown kinds must hide the picking affordance rather than fail.
#[derive(Clone)]
pub enum DirectoryPickerCapability {
    Native(Arc<dyn DirectoryPickerNativeCapability>),
    Browse(Arc<dyn DirectoryPickerBrowseCapability>),
    Extension(DirectoryPickerExtensionCapability),
}

impl DirectoryPickerCapability {
    /// Exact capability discriminator used by the TypeScript wire contract.
    pub fn kind(&self) -> &str {
        match self {
            Self::Native(_) => "native",
            Self::Browse(_) => "browse",
            Self::Extension(extension) => extension.kind(),
        }
    }

    pub fn native(&self) -> Option<&Arc<dyn DirectoryPickerNativeCapability>> {
        match self {
            Self::Native(capability) => Some(capability),
            _ => None,
        }
    }

    pub fn browse(&self) -> Option<&Arc<dyn DirectoryPickerBrowseCapability>> {
        match self {
            Self::Browse(capability) => Some(capability),
            _ => None,
        }
    }

    pub fn extension(&self) -> Option<&DirectoryPickerExtensionCapability> {
        match self {
            Self::Extension(capability) => Some(capability),
            _ => None,
        }
    }
}
