//! Client-owned observation of the optional native update carrier.
//!
//! This is the Rust peer of `desktop-update-source.ts`: the source owns carrier
//! subscription state, while the shell executor drives the platform futures and
//! calls these transition methods on the UI thread.

use crate::units::u158a::types::{
    DesktopUpdatePhase, DesktopUpdatePresentation, DesktopUpdateView,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopUpdateSource {
    view: DesktopUpdateView,
    received: bool,
    opening_operation: Option<u64>,
    next_opening_operation: u64,
    live: bool,
}

impl DesktopUpdateSource {
    pub fn new() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }

    pub fn view(&self) -> &DesktopUpdateView {
        &self.view
    }

    /// A push update wins over any earlier status read and completes an open
    /// operation only when the shell-owned download actually starts.
    pub fn receive_presentation(&mut self, presentation: DesktopUpdatePresentation) {
        if !self.live {
            return;
        }
        self.received = true;
        let started_download = presentation.phase == DesktopUpdatePhase::Downloading
            && self.view.presentation.as_ref().map(|state| state.phase)
                != Some(DesktopUpdatePhase::Downloading);
        if started_download {
            self.opening_operation = None;
        }
        self.view.presentation = Some(presentation);
        self.view.failed = false;
        if started_download {
            self.view.opening = false;
        }
    }

    pub fn finish_status_read(&mut self, presentation: DesktopUpdatePresentation) {
        if self.live && !self.received {
            self.view.presentation = Some(presentation);
        }
    }

    pub fn fail_status_read(&mut self) {
        if self.live && !self.received {
            self.view.failed = true;
        }
    }

    pub fn can_open(&self) -> bool {
        if !self.live || self.view.opening {
            return false;
        }
        self.view.presentation.as_ref().is_none_or(|state| {
            state.configuration_error.is_some()
                || !matches!(
                    state.phase,
                    DesktopUpdatePhase::Checking
                        | DesktopUpdatePhase::Verifying
                        | DesktopUpdatePhase::Installing
                )
        })
    }

    /// Admit one user open action; concurrent clicks join the shell operation.
    pub fn begin_open(&mut self) -> Option<u64> {
        if !self.can_open() {
            return None;
        }
        self.next_opening_operation = self.next_opening_operation.saturating_add(1).max(1);
        let operation = self.next_opening_operation;
        self.opening_operation = Some(operation);
        self.view.opening = true;
        Some(operation)
    }

    pub fn finish_open(&mut self, operation: u64, failed: bool) {
        if self.live && self.opening_operation == Some(operation) {
            self.opening_operation = None;
            self.view.opening = false;
            if failed {
                self.view.failed = true;
            }
        }
    }

    pub fn dispose(&mut self) {
        self.live = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_start_is_the_only_push_that_completes_opening() {
        let mut source = DesktopUpdateSource::new();
        let operation = source.begin_open().expect("first open admitted");
        assert!(source.begin_open().is_none());
        source.receive_presentation(DesktopUpdatePresentation {
            phase: DesktopUpdatePhase::Available,
            ..DesktopUpdatePresentation::idle()
        });
        assert!(source.view().opening);
        source.receive_presentation(DesktopUpdatePresentation {
            phase: DesktopUpdatePhase::Downloading,
            ..DesktopUpdatePresentation::idle()
        });
        assert!(!source.view().opening);
        source.finish_open(operation, false);
        assert!(!source.view().failed);
    }

    #[test]
    fn download_start_does_not_reuse_the_first_operation_identity() {
        let mut source = DesktopUpdateSource::new();
        let first = source.begin_open().expect("first open admitted");
        source.receive_presentation(DesktopUpdatePresentation {
            phase: DesktopUpdatePhase::Downloading,
            ..DesktopUpdatePresentation::idle()
        });
        let second = source
            .begin_open()
            .expect("download may open configuration");
        assert_ne!(first, second);
        source.finish_open(first, true);
        assert!(source.view().opening);
        assert!(!source.view().failed);
        source.finish_open(second, false);
        assert!(!source.view().opening);
    }

    #[test]
    fn busy_phases_block_open_and_action_failure_is_visible() {
        let mut source = DesktopUpdateSource::new();
        source.receive_presentation(DesktopUpdatePresentation {
            phase: DesktopUpdatePhase::Verifying,
            ..DesktopUpdatePresentation::idle()
        });
        assert!(source.begin_open().is_none());
        source.receive_presentation(DesktopUpdatePresentation::idle());
        let operation = source.begin_open().expect("idle may open");
        source.finish_open(operation, true);
        assert!(source.view().failed);
        assert!(!source.view().opening);
    }
}
