//! Migration unit `u150b` — the Models settings section (`ModelsSection.tsx`).
//!
//! Pure helpers live in `logic.rs`; the GPUI section in `section.rs`. The
//! child-slot seats of the oracle (`settings.models.provider-card`,
//! `settings.models.footer`) are the narrow [`ModelsSlotHost`] facade: the
//! integrator binds contributions there, since this crate cannot know the
//! shell's slot registry. Snapshots arrive through
//! [`ModelsSection::update_snapshot`]; the integrator subscribes to the store
//! and forwards publications (same pattern as the onboarding units).

mod logic;
mod section;

pub use logic::{
    AddMode, EditorTarget, ProviderIdentity, key_configured_of, needs_setup, provider_copy,
    provider_target_label, remove_provider_profile, target_of,
};
pub use section::{EmptySlots, ModelsSection, ModelsSlotHost};
