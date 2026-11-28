//! Migration unit `u098b` — Cordis inventory state machine, run-card ownership
//! index, slot vocabulary, and the verbatim eight-language locale dictionaries.
//!
//! Mirrors the oracle files `inventory.ts`, `run-card-index.ts`, `slots.ts`,
//! `locales.ts` and `status.ts` of `packages/extensions/ui-cordis/src/client`.
//! The `apply` wiring of `index.ts` binds cross-lane services (slots, locale,
//! remote runner) that the GPUI host integrates elsewhere; the seams it needs
//! are documented in [`slots`].

// The deepened u098a implementation owns these oracle interiors; keep this unit as a
// compatibility projection rather than compiling the narrower duplicate state machines.
pub use crate::units::u098a::*;
