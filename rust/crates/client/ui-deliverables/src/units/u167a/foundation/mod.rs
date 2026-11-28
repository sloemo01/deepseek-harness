//! Native visual foundation re-exported from `dsh-ui-prelude`.
//!
//! `dsh-ui-prelude` owns the GPUI projections and icon artwork, while
//! `dsh-client-ui-core` owns the platform-neutral locale catalog, metrics, and
//! token values projected by the prelude. This facade keeps the migration-unit
//! import path (`crate::units::u167a::foundation::…`) stable without carrying a
//! copy; the GPUI re-exports below mirror exactly what the unit code imports.

pub use dsh_ui_prelude::gpui;
pub use dsh_ui_prelude::gpui::{div, prelude::*, px, rgb, size};
pub use dsh_ui_prelude::*;
