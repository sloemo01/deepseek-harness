//! Specialized native tool-view rows.
//!
//! This unit ports the keyed toolview assemblies: generic fallback dispatch,
//! ask-user-question pairing/state, Bash's standalone disclosure row, plan
//! summaries, file mutation sizing, read/read_image/office path behavior,
//! search/web classification, details-row title/icon selection, and todo row
//! summaries. Model derivation is platform-neutral; GPUI adapters are isolated
//! in [`view`]. Rich card painting is a documented cross-lane seam: this unit
//! carries complete typed card material in [`rows::ToolCardMaterial`], while
//! the shared rich card renderer is owned by neighboring tool-card units.

pub mod ask;
pub mod plan;
pub mod rows;
pub mod terminal;

// The deepened u127a implementation owns the native GPUI row renderer. The
// additive fallback adapter in view.rs was written against the narrower u127b/c
// row API, so it stays as migration evidence rather than compiling a duplicate
// render surface.
