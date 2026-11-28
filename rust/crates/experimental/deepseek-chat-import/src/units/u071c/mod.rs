//! Native client behavior for the DeepSeek archive importer.
//!
//! The unit is split into wire validation, streamed upload transport, exact
//! localization, platform-neutral dialog state, and the GPUI presentation
//! adapter. Non-GPUI consumers can reuse every module except `view` without
//! duplicating import behavior.

pub mod locales;
pub mod model;
pub mod mount;
pub mod upload;
pub mod view;
pub mod wire;

pub use locales::*;
pub use model::*;
pub use mount::*;
pub use upload::*;
pub use view::*;
pub use wire::*;
