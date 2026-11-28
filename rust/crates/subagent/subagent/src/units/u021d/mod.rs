//! Migration unit `u021d`: projection vocabulary/folds, structured-output
//! capture, and the seam's consumer-facing contracts.

pub mod projection;
pub mod projection_types;
pub mod structured;
pub mod types;

pub use projection::*;
pub use projection_types::*;
pub use structured::*;
pub use types::*;
