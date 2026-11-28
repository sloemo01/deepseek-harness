//! Native visual foundation re-exported from `dsh-ui-prelude`.
//!
//! `dsh-ui-prelude` is the single owner of the generated catalogs, tokens, and
//! icon artwork, plus the theme/metric/locale behavior built over them. This
//! facade keeps the migration-unit import path
//! (`crate::units::u167a::foundation::…`) stable without carrying a copy; the
//! GPUI re-exports below mirror exactly what the unit code imports.

pub use dsh_ui_prelude::gpui;
pub use dsh_ui_prelude::gpui::{div, prelude::*, px, rgb, size};
pub use dsh_ui_prelude::*;
