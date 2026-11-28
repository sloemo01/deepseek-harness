//! Migration unit `u011a` for `packages/host/directory-picker`.
//!
//! Native Rust port of the directory-picker capability seam: the client-safe
//! browse vocabulary, closed typed failures, backend interaction shapes, and
//! the `directoryPicker` Cordis service-registration facade.

pub mod capability;
pub mod error;
pub mod service;
pub mod types;

pub use capability::{
    DirectoryPickerBrowseCapability, DirectoryPickerCapability, DirectoryPickerExtensionCapability,
    DirectoryPickerNativeCapability,
};
pub use error::{DirectoryPickerError, DirectoryPickerErrorCode};
pub use service::{DIRECTORY_PICKER_SERVICE_KEY, DirectoryPicker, directory_picker};
pub use types::{DirectoryEntry, DirectoryListing};
