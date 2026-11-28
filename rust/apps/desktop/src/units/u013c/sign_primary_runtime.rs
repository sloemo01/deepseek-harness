//! Sign Windows runtime code before executing it, preserving signature-first ordering.

use std::path::Path;

use dsh_prelude::{anyhow::Result, async_trait, serde_json::Value, serde_json::json};

/// Runtime descriptor evidence. The runtime-tree owner defines the concrete
/// schema; this orchestration passes the exact value through without mutation.
pub type DesktopRuntimeDescriptor = Value;

/// Cross-lane operations supplied by Windows code signing and runtime-tree units.
#[async_trait]
pub trait WindowsRuntimeSigningBackend: Send + Sync {
    async fn sign_windows_code(&self, root: &Path) -> Result<()>;
    async fn verify_desktop_runtime(
        &self,
        root: &Path,
        version: &str,
    ) -> Result<DesktopRuntimeDescriptor>;
    async fn write_desktop_runtime(
        &self,
        root: &Path,
        descriptor: &DesktopRuntimeDescriptor,
    ) -> Result<()>;
    fn record(&self, event: Value);
}

/// Sign bundled interpreters before their smoke checks.
pub async fn sign_windows_primary_runtime(
    root: &Path,
    backend: &dyn WindowsRuntimeSigningBackend,
    smoke: impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    backend.sign_windows_code(root).await?;
    smoke(root)?;
    backend.record(json!({ "type": "primary-runtime-smoke-success" }));
    Ok(())
}

/// Seal application dependency hashes only after all Windows code is signed.
pub async fn sign_windows_desktop_runtime<F, Fut>(
    root: &Path,
    version: &str,
    backend: &dyn WindowsRuntimeSigningBackend,
    smoke: F,
) -> Result<()>
where
    F: Fn(&DesktopRuntimeDescriptor) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let descriptor = backend.verify_desktop_runtime(root, version).await?;
    backend.sign_windows_code(root).await?;
    backend.write_desktop_runtime(root, &descriptor).await?;
    let signed = backend.verify_desktop_runtime(root, version).await?;
    smoke(&signed).await?;
    backend.verify_desktop_runtime(root, version).await?;
    Ok(())
}
