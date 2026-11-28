//! Single-directory native picker surface.
//!
//! This unit mirrors both published halves of
//! `packages/client/ui-directory-picker-native`:
//!
//! - the root/node half is the inert [`apply`] loader seat;
//! - the browser/Desktop half is the renderless flow in [`client`], backed by
//!   GPUI's native platform chooser rather than Electron or a WebView.

mod composition;
mod flow;
mod local;

/// Client-surface namespace, matching the source package's `./client` export.
pub mod client {
    pub use super::composition::{
        ACCESS_ENDPOINT, AccessChange, AccessComposition, DirectoryFlowRegistration,
        DirectoryFlowSlots, INJECT, RegistrationSet, SLOTS, SlotContribution, apply,
        install_directory_flows, select_picker,
    };
    pub use super::flow::{
        DirectoryFlowOwnerProps, DirectoryPath, Flow, NativeDirectoryFlow, NativeFlowInjected,
        Outcome, PickFuture, PickResult, Request,
    };
    pub use super::local::{LocalDirectoryPicker, local_injected, pick_local};
}

pub use client::{
    ACCESS_ENDPOINT, AccessChange, AccessComposition, DirectoryFlowOwnerProps,
    DirectoryFlowRegistration, DirectoryFlowSlots, DirectoryPath, Flow, INJECT,
    LocalDirectoryPicker, NativeDirectoryFlow, NativeFlowInjected, Outcome, PickFuture, PickResult,
    RegistrationSet, Request, SLOTS, SlotContribution, install_directory_flows, local_injected,
    pick_local, select_picker,
};

/// Host plugin body — no host-side behavior for this surface plugin.
///
/// This is intentionally inert, exactly like `src/index.ts`; it exists so the
/// plugin keeps a host loader seat while the native client half performs the
/// actual composition.
pub fn apply() {}
