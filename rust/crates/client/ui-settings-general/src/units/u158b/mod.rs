//! Native client behavior and GPUI presentation (`u158b`).
//!
//! Scope: the component tree, Desktop carrier sources, and package composition
//! contract from the TypeScript oracle. `u158c` owns the platform-neutral shell
//! stores/locales; `u158a` owns the preload wire types reused here.

pub mod composition;
pub mod desktop_channel_source;
pub mod desktop_update_source;
pub mod host_release;
pub mod shell_runtime;
pub mod snapshot;
pub mod update_indicator;
pub mod views;

pub use composition::*;
pub use desktop_channel_source::{
    BridgeFailure, ChannelNotice, ChannelNoticeOutcome, DesktopChannelBridge,
    DesktopChannelSnapshot, DesktopChannelSource,
};
pub use desktop_update_source::{DesktopUpdateBridge, DesktopUpdateSource};
pub use host_release::{
    ClientReleaseChange, HostReleasePromptModel, ReleaseTransition, WebBootRelease,
    host_release_prompt_model, transition_text,
};
pub use shell_runtime::{
    CONNECTING_MIN_VISIBLE_MS, ConnectionIndicatorController, ConnectionIndicatorState,
    OnboardingCoordinator, RECOVERY_CONFIRMATION_MS,
};
pub use update_indicator::{
    DesktopUpdateBadgeModel, DesktopUpdateIndicatorModel, UpdateCopy, desktop_update_badge_model,
    desktop_update_indicator_model, update_copy,
};
pub use views::*;
