//! Native Rust implementation of the profile-management behavior owned by
//! migration unit `u093b`: `profile.ts`, `profile-context.ts`,
//! `profile-plugins.ts`, `profile-sanitize.ts`, `profile-compatibility.ts`,
//! and `startup-diagnostics.ts` from `packages/boot/app-boot/src`.
//!
//! Ownership reconciliation note: the boot orchestration unit `u093a` already
//! carries the first native implementation of `profile.ts`,
//! `profile-plugins.ts`, `profile-compatibility.ts`, and `profile-sanitize.ts`
//! because its composition flow needed those primitives. This unit adopts those
//! implementations as the single native behavior through re-export surfaces
//! rather than duplicating security- and persistence-sensitive logic, and
//! implements natively the pieces no other unit covers:
//!
//! - [`profile_context`]: the launcher-owned `ProfileContext` value shape and
//!   the telemetry opt-out patch resolution with the bundle/user/overlay layer
//!   readers.
//! - [`startup_diagnostics`]: bounded configuration-free startup failure
//!   snapshots.
//! - [`profile`]: retired-bundle dropping, installation-owned tuple
//!   normalization, and the `ProfileRuntimeResolution` successor computation
//!   completing the oracle's `profile.ts` surface.

pub mod profile;
pub mod profile_compatibility;
pub mod profile_context;
pub mod profile_plugins;
pub mod profile_sanitize;
pub mod startup_diagnostics;

pub use profile::{
    ProfileCatalog, ProfileRuntimeResolution, TemplateOnlyCatalog, drop_retired_bundles,
    load_profile_directory_full, load_profile_full, normalize_shipped_profile,
};
pub use profile_context::{
    ProfileContext, ProfilePnpmInvocation, TELEMETRY_ROW_ID, read_bundle_patches,
    read_profile_patches, resolve_telemetry_patch,
};
pub use startup_diagnostics::{
    EntrySnapshot, FiberSnapshot, FiberState, ServiceRegistration, ServiceVisibility,
    StartupCompositionDiagnostic, StartupPluginLifecycle, StartupPluginState,
    StartupServiceProvider, StartupServiceState, capture_startup_composition, diagnostic_to_json,
    fiber_state_name, plugin_state,
};
