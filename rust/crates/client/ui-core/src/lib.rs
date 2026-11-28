//! Platform-neutral browser/desktop UI state and view-model types.
//!
//! This crate deliberately has no GPUI, Leptos, DOM, Tokio, host-transport, or
//! persistence dependency. Render adapters own pixels and input events; this
//! crate owns deterministic geometry, theme/locale identity, and parsed
//! document structure shared by those adapters.

pub mod layout;
pub mod locale;
pub mod markdown;
pub mod shortcuts;
pub mod theme;
