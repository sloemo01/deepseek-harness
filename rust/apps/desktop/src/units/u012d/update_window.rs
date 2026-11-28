//! Native window preparation before an update confirmation can stop the Host.

use std::time::Duration;

pub const FULLSCREEN_EXIT_TIMEOUT: Duration = Duration::from_millis(5_000);

/// Minimal native window seam required by update preparation.
pub trait DesktopUpdateWindow {
    fn is_destroyed(&self) -> bool;
    fn is_full_screen(&self) -> bool;
    fn exit_full_screen(&self) -> Result<(), String>;
}

/// Decision made before installation confirmation. Timeouts are represented as
/// the exact stable preparation failure consumed by update presentation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopUpdateWindowPreparation {
    Destroyed,
    Ready,
    RequiresFullscreenExit,
}

pub fn prepare_desktop_update_window_decision(
    window: &impl DesktopUpdateWindow,
    macos: bool,
) -> DesktopUpdateWindowPreparation {
    if window.is_destroyed() {
        DesktopUpdateWindowPreparation::Destroyed
    } else if !macos || !window.is_full_screen() {
        DesktopUpdateWindowPreparation::Ready
    } else {
        DesktopUpdateWindowPreparation::RequiresFullscreenExit
    }
}

/// Await one fullscreen transition with the oracle's five-second bound. Event
/// subscription remains a native-window-owner responsibility; this helper only
/// enforces the deadline around a caller supplied transition future.
pub async fn await_fullscreen_exit<F: Future<Output = bool>>(
    transition: F,
) -> Result<bool, DesktopUpdateWindowPreparationError> {
    match dsh_prelude::tokio::time::timeout(FULLSCREEN_EXIT_TIMEOUT, transition).await {
        Ok(survived) => Ok(survived),
        Err(_) => Err(DesktopUpdateWindowPreparationError::FullscreenTimeout),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopUpdateWindowPreparationError {
    FullscreenTimeout,
}
