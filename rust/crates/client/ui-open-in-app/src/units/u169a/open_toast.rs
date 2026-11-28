//! Native-open feedback that survives the initiating panel: mobile success and all failures.

use std::cell::Cell;
use std::rc::Rc;

use dsh_client_store::cell::SnapshotStore;

use super::outcome::OpenInAppOutcome;

/// One announced gesture; `seq` keys the banner so a repeat restarts it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenInAppToastState {
    pub outcome: OpenInAppOutcome,
    pub seq: u64,
}

/// The one outcome store the overlay entry shows.
///
/// `mobile` binds the oracle's `isMobileDevice()`: failures announce on every
/// device and acknowledged opens or reveals only on mobile. Native desktop
/// builds pass `false`; the parameter stays because the rule is product copy,
/// not platform accident.
pub struct OpenInAppToastSource {
    /// Current notice for the overlay entry, or `None` while none shows.
    pub toast: SnapshotStore<Option<OpenInAppToastState>>,
    seq: Cell<u64>,
    mobile: bool,
}

impl OpenInAppToastSource {
    pub fn new(mobile: bool) -> Rc<Self> {
        Rc::new(Self {
            toast: SnapshotStore::new(None),
            seq: Cell::new(0),
            mobile,
        })
    }

    /// Announce failures on every device and acknowledged opens or reveals on
    /// mobile. Desktop successes and skipped gestures leave the current notice
    /// unchanged.
    pub fn report(&self, outcome: OpenInAppOutcome) {
        if outcome == OpenInAppOutcome::Skipped {
            return;
        }
        let failed = matches!(outcome, OpenInAppOutcome::Failed(_));
        if !failed && !self.mobile {
            return;
        }
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        self.toast.set(Some(OpenInAppToastState { outcome, seq }));
    }

    /// Clear the shown notice.
    pub fn dismiss(&self) {
        self.toast.set(None);
    }
}

/// Copy key of one announced outcome (`path.opened` / `path.revealed` /
/// `path.openError` / `path.revealError`).
pub fn toast_copy_key(outcome: &OpenInAppOutcome) -> &'static str {
    match outcome {
        OpenInAppOutcome::Opened => "path.opened",
        OpenInAppOutcome::Revealed => "path.revealed",
        OpenInAppOutcome::Failed(failure) => match failure {
            super::outcome::OpenInAppPathFailure::OpenError => "path.openError",
            super::outcome::OpenInAppPathFailure::RevealError => "path.revealError",
        },
        // Skipped gestures never reach the store; the key is unreachable copy.
        OpenInAppOutcome::Skipped => "path.opened",
    }
}
