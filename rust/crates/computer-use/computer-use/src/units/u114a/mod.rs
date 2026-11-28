//! Exclusive named registration for the computer-use capability.
//!
//! Ported from `packages/computer-use/computer-use/src/index.ts` and
//! `brand.ts`. The driver adapter re-exports preserve the existing migration
//! surface used by computer provider implementations; the registry itself only
//! owns provider names and never selects or installs a driver.

use dsh_browser_use_browser_use::units::u108a::provider::Capability;
pub use dsh_browser_use_browser_use::units::u108a::provider::{Driver, DriverTool, Registration};
use dsh_prelude::serde::{Deserialize, Serialize};
use std::{
    borrow::Borrow,
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Cordis service key under which the TypeScript service is published.
pub const SERVICE_NAME: &str = "computerUse";

pub enum ComputerUse {}

impl Capability for ComputerUse {
    const NAME: &'static str = "computer use";
}

/// Provider-owned name identifying a computer-use registration.
///
/// The TypeScript brand is compile-time-only, so the runtime representation is
/// exactly the underlying string. Branding performs no validation or rewriting.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ComputerUseProviderName(String);

impl ComputerUseProviderName {
    /// Brand a provider-owned name without changing or validating it.
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// Borrow the primitive provider name.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the brand and return the primitive provider name.
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl Borrow<str> for ComputerUseProviderName {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for ComputerUseProviderName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ComputerUseProviderName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Brand a provider-owned name without changing or validating it.
pub fn computer_use_provider_name(name: impl Into<String>) -> ComputerUseProviderName {
    ComputerUseProviderName::new(name)
}

#[derive(Debug, Default)]
struct ProviderSlot {
    name: Option<ComputerUseProviderName>,
    generation: u64,
}

/// Owns one optional provider registration in the shared computer-use service.
#[derive(Clone, Default)]
pub struct ComputerUseRegistry {
    slot: Arc<Mutex<ProviderSlot>>,
}

impl ComputerUseRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Name of the registered provider, including while its resources are closing.
    pub fn provider_name(&self) -> Option<ComputerUseProviderName> {
        self.slot
            .lock()
            .expect("computer-use provider slot poisoned")
            .name
            .clone()
    }

    /// Reserve the sole provider slot until the returned registration is disposed.
    ///
    /// A second registration fails even when it repeats the current name. The
    /// registration token is idempotent: disposing it again cannot remove a
    /// later replacement, matching the Cordis effect disposer contract.
    pub fn register(
        &self,
        name: ComputerUseProviderName,
    ) -> Result<ComputerUseRegistration, AlreadyRegistered> {
        let mut slot = self
            .slot
            .lock()
            .expect("computer-use provider slot poisoned");
        if let Some(active) = &slot.name {
            return Err(AlreadyRegistered {
                active: active.as_str().to_owned(),
            });
        }
        let generation = slot.generation.wrapping_add(1);
        slot.generation = generation;
        slot.name = Some(name);
        Ok(ComputerUseRegistration {
            slot: Arc::clone(&self.slot),
            generation,
            released: AtomicBool::new(false),
        })
    }
}

/// Registration conflict diagnostic using the exact TypeScript message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyRegistered {
    active: String,
}

impl AlreadyRegistered {
    pub fn active_provider(&self) -> &str {
        &self.active
    }
}

impl fmt::Display for AlreadyRegistered {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "computer use provider \"{}\" is already registered",
            self.active
        )
    }
}

impl std::error::Error for AlreadyRegistered {}

/// Exclusive computer-use provider registration token.
///
/// Keep this value until the provider has stopped admitting tool calls, closed
/// its resources, and awaited owned work. Dropping it releases the slot.
#[derive(Debug)]
#[must_use = "keep the registration until the provider has finished teardown"]
pub struct ComputerUseRegistration {
    slot: Arc<Mutex<ProviderSlot>>,
    generation: u64,
    released: AtomicBool,
}

impl ComputerUseRegistration {
    /// Release this exact registration. Repeating the call is a no-op and can
    /// never remove a later registration, as with a Cordis effect disposer.
    pub fn dispose(&self) {
        let mut slot = self
            .slot
            .lock()
            .expect("computer-use provider slot poisoned");
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        if slot.generation == self.generation {
            slot.name = None;
        }
    }
}

impl Drop for ComputerUseRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brands_without_changing_or_validating_the_primitive() {
        for primitive in ["", "cua-driver-mcp", "提供方 unicode"] {
            let branded = computer_use_provider_name(primitive);
            assert_eq!(branded.as_str(), primitive);
            assert_eq!(branded.to_string(), primitive);
            assert_eq!(branded.as_ref(), primitive);
            assert_eq!(
                dsh_prelude::serde_json::to_string(&branded).unwrap(),
                dsh_prelude::serde_json::to_string(primitive).unwrap()
            );
            let decoded: ComputerUseProviderName = dsh_prelude::serde_json::from_str(
                &dsh_prelude::serde_json::to_string(primitive).unwrap(),
            )
            .unwrap();
            assert_eq!(decoded, branded);
        }
    }

    #[test]
    fn rejects_a_second_provider_and_a_repeated_disposer_cannot_remove_replacement() {
        let registry = ComputerUseRegistry::new();
        assert!(registry.provider_name().is_none());

        let mcp = computer_use_provider_name("cua-driver-mcp");
        let native = computer_use_provider_name("cua-driver-native");
        let first = registry.register(mcp.clone()).unwrap();
        assert_eq!(registry.provider_name(), Some(mcp.clone()));

        for repeated in [mcp.clone(), native.clone()] {
            let error = registry.register(repeated).unwrap_err();
            assert_eq!(error.active_provider(), "cua-driver-mcp");
            assert_eq!(
                error.to_string(),
                "computer use provider \"cua-driver-mcp\" is already registered"
            );
        }

        first.dispose();
        assert!(registry.provider_name().is_none());
        let replacement = registry.register(native.clone()).unwrap();

        first.dispose();
        assert_eq!(registry.provider_name(), Some(native.clone()));

        replacement.dispose();
        assert!(registry.provider_name().is_none());
    }

    #[test]
    fn dropping_the_token_releases_the_slot() {
        let registry = ComputerUseRegistry::new();
        {
            let _registration = registry
                .register(computer_use_provider_name("cua-driver-mcp"))
                .unwrap();
            assert_eq!(registry.provider_name().unwrap().as_str(), "cua-driver-mcp");
        }
        assert!(registry.provider_name().is_none());
    }
}
