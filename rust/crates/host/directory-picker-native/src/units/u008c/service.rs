//! Service half of the native backend, port of `index.ts`: the
//! `ctx.directoryPicker` native implementation exposing a stable capability
//! object per service life.
//!
//! Cross-lane facade note: the `DirectoryPicker` service base and the
//! discriminated capability union live in the seam crate
//! `dsh-host-directory-picker` (migration unit `u011a`), which is still a
//! placeholder owned by another lane. The narrow local definitions below
//! carry exactly the native half of that contract; the integrator should
//! replace them with the seam crate's types once it lands. Cordis
//! registration itself is a host-runtime concern outside this unit.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::units::u008c::native_picker::{
    DirectoryPickerInternals, PickerError, pick_native_directory,
};

/// The native interaction capability: one OS chooser on the host display.
/// Consumers may capture the object across calls; it is stable per service
/// life (one `Arc` clone of the same allocation).
pub struct DirectoryPickerNativeCapability {
    internals: Arc<NativeCapabilityInternals>,
}

struct NativeCapabilityInternals {
    platform: Option<&'static str>,
}

/// The capability kind discriminator, mirroring the seam's `kind: 'native'`.
pub const NATIVE_CAPABILITY_KIND: &str = "native";

impl DirectoryPickerNativeCapability {
    /// The discriminant consumers switch on.
    pub fn kind(&self) -> &'static str {
        "native"
    }

    /// Open the chooser and wait for the operator.
    ///
    /// * `signal` — caller/connection lifetime; cancellation terminates the
    ///   chooser.
    ///
    /// Returns the chosen absolute path, or `None` when the operator cancels.
    pub async fn pick(&self, signal: CancellationToken) -> Result<Option<String>, PickerError> {
        let internals = DirectoryPickerInternals {
            platform: self.internals.platform,
            ..Default::default()
        };
        pick_native_directory(&signal, &internals).await
    }
}

/// The `ctx.directoryPicker` native implementation.
///
/// Loading it registers the `native` capability for the service lifetime —
/// in the TypeScript original through cordis' `Service` base; in the Rust
/// migration the host runtime performs registration and disposal, and this
/// type only carries the stable capability.
pub struct NativeDirectoryPicker {
    capability: Arc<DirectoryPickerNativeCapability>,
}

impl Default for NativeDirectoryPicker {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeDirectoryPicker {
    pub fn new() -> Self {
        Self {
            capability: Arc::new(DirectoryPickerNativeCapability {
                internals: Arc::new(NativeCapabilityInternals { platform: None }),
            }),
        }
    }

    /// Test constructor with a platform override for the capability.
    pub fn with_platform(platform: &'static str) -> Self {
        Self {
            capability: Arc::new(DirectoryPickerNativeCapability {
                internals: Arc::new(NativeCapabilityInternals {
                    platform: Some(platform),
                }),
            }),
        }
    }

    /// The native interaction capability. Stability: repeated calls return
    /// clones of one allocation, so consumers may capture it across calls.
    pub fn capability(&self) -> Arc<DirectoryPickerNativeCapability> {
        Arc::clone(&self.capability)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_is_stable_across_calls() {
        let picker = NativeDirectoryPicker::new();
        let first = picker.capability();
        let second = picker.capability();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.kind(), "native");
        assert_eq!(NATIVE_CAPABILITY_KIND, "native");
    }
}
