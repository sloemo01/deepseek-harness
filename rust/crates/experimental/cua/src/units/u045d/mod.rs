//! Client-side Computer Use permission UI logic: exact locale dictionaries, the
//! permission controller projection, application/system-input approval selection,
//! and panel view derivation. Render adapters (GPUI) consume these platform-neutral
//! view states; all copy, geometry tokens and state transitions are pinned here.

pub mod approval;
pub mod controller;
pub mod locales;
pub mod mount;
pub mod panel;

pub use approval::{ApprovalCard, assemble_approval_card, select_application_approval};
pub use controller::{
    PermissionProjection, PermissionToast, PermissionView, SystemPermissionState, system_ready,
};
pub use locales::{KEYS, LOCALES, NS, format_copy, lookup, split_application_copy};
