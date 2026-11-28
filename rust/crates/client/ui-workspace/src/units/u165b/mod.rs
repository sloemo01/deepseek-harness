//! Workspace browser tree rows (`u165b`).
//!
//! `model` carries the platform-neutral status/time/path/drag rules; `view`
//! carries the native GPUI presentation translated from `Rows.tsx`.

pub mod model;
pub mod view;

pub use model::*;
pub use view::*;
