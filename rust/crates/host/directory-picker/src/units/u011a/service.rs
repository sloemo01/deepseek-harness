//! Cordis service registration facade for `ctx.directoryPicker`.

use std::sync::Arc;

use dsh_cordis::{Context, ContextError, Plugin};
use dsh_prelude::{anyhow, async_trait};

use super::capability::DirectoryPickerCapability;

/// Exact Cordis service key used by the TypeScript seam.
pub const DIRECTORY_PICKER_SERVICE_KEY: &str = "directoryPicker";

/// Directory-picking service value registered under `ctx.directoryPicker`.
///
/// The TypeScript oracle is an abstract Cordis `Service` subclass. Rust has no
/// inheritance, so this unit uses a narrow facade with the same externally
/// visible behavior: mounting one instance publishes the service under the
/// exact key, mounting a second one fails through Cordis' duplicate-service
/// behavior, and teardown removes the registration. Backend implementations
/// keep their interaction state inside the capability trait objects and pass
/// the stable capability value to [`DirectoryPicker::new`].
#[derive(Clone)]
pub struct DirectoryPicker {
    capability: DirectoryPickerCapability,
}

impl DirectoryPicker {
    pub fn new(capability: DirectoryPickerCapability) -> Self {
        Self { capability }
    }

    /// The backend's interaction capability. The returned clone shares the
    /// same trait objects, preserving the oracle's stability guarantee for
    /// consumers that capture it across calls.
    pub fn capability(&self) -> DirectoryPickerCapability {
        self.capability.clone()
    }

    /// Publish this service for one activation and remove it at teardown.
    pub fn register(&self, ctx: &Context) -> Result<(), ContextError> {
        ctx.provide(DIRECTORY_PICKER_SERVICE_KEY, Arc::new(self.clone()))
    }
}

#[async_trait]
impl Plugin for DirectoryPicker {
    fn name(&self) -> &'static str {
        "directoryPicker"
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        self.register(ctx)?;
        Ok(())
    }
}

/// `ctx.directoryPicker` lookup equivalent.
pub fn directory_picker(ctx: &Context) -> Option<Arc<DirectoryPicker>> {
    ctx.get(DIRECTORY_PICKER_SERVICE_KEY)
}

#[cfg(test)]
mod tests {
    use dsh_cordis::Runtime;
    use dsh_prelude::async_trait;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::units::u011a::capability::DirectoryPickerNativeCapability;

    struct StubNative;

    #[async_trait]
    impl DirectoryPickerNativeCapability for StubNative {
        async fn pick(&self, _signal: CancellationToken) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
    }

    fn stub_service() -> DirectoryPicker {
        DirectoryPicker::new(DirectoryPickerCapability::Native(Arc::new(StubNative)))
    }

    #[tokio::test]
    async fn registers_as_directory_picker_and_rejects_a_second_provider() {
        let mut runtime = Runtime::new();
        runtime.mount(&stub_service()).await.unwrap();

        let registered = runtime
            .get::<DirectoryPicker>(DIRECTORY_PICKER_SERVICE_KEY)
            .unwrap();
        assert_eq!(registered.capability().kind(), "native");
        assert!(runtime.mount(&stub_service()).await.is_err());
        assert!(runtime.has(DIRECTORY_PICKER_SERVICE_KEY));

        runtime.shutdown().await;
    }
}
