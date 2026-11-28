//! Native owner/viewer client behavior for LiveShare.
//!
//! This unit ports the browser client modules assigned to `u049b`: share-capability
//! selection, share creation, owner sign-in state, wire readers, the viewer model seat,
//! owner-only plugin warnings, and viewer composer confinement. Platform-neutral state
//! machines live beside narrow GPUI render adapters; browser-only host seams are traits
//! or event values so the native shell and a future WASM shell can supply their own
//! document, connection, and navigation implementations.

pub mod capabilities;
pub mod create_form;
pub mod owner_identity_login;
pub mod share_types;
pub mod viewer_model;
pub mod viewer_plugin_warning;
pub mod viewer_session_plugin;

pub use capabilities::*;
pub use create_form::*;
pub use owner_identity_login::*;
pub use share_types::*;
pub use viewer_model::*;
pub use viewer_plugin_warning::*;
pub use viewer_session_plugin::*;
