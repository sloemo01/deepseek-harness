//! Shared channel observation and optimistic selection state.
//!
//! Exact Rust peer of `desktop-channel-source.ts`; asynchronous bridge execution
//! stays in the native shell adapter.

use crate::units::u158a::types::{
    DesktopChannelChangeFailure, DesktopChannelChangeResult, DesktopChannelError,
    DesktopChannelState, DesktopUpdateChannel,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelNoticeOutcome {
    Configuration,
    Applied,
    Save,
    Format,
    Permission,
    Apply,
    Uncertain,
}

impl ChannelNoticeOutcome {
    pub fn locale_key(self) -> &'static str {
        match self {
            Self::Configuration => "desktop.channel.result.configuration",
            Self::Applied => "desktop.channel.result.applied",
            Self::Save => "desktop.channel.result.save",
            Self::Format => "desktop.channel.result.format",
            Self::Permission => "desktop.channel.result.permission",
            Self::Apply => "desktop.channel.result.apply",
            Self::Uncertain => "desktop.channel.result.uncertain",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelNotice {
    pub sequence: u64,
    pub outcome: ChannelNoticeOutcome,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopChannelSnapshot {
    pub state: Option<DesktopChannelState>,
    pub failed: bool,
    pub pending: Option<DesktopUpdateChannel>,
    pub notice: Option<ChannelNotice>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopChannelSource {
    snapshot: DesktopChannelSnapshot,
    revision: u64,
    sequence: u64,
    live: bool,
}

impl DesktopChannelSource {
    pub fn new() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }

    pub fn snapshot(&self) -> &DesktopChannelSnapshot {
        &self.snapshot
    }

    pub fn receive_subscription_state(&mut self, state: DesktopChannelState) {
        if !self.live {
            return;
        }
        self.revision = self.revision.saturating_add(1);
        self.receive(state);
    }

    pub fn finish_initial_read(&mut self, state: DesktopChannelState) {
        if self.live && self.revision == 0 {
            self.receive(state);
        }
    }

    pub fn fail_initial_read(&mut self) {
        if self.live && self.revision == 0 {
            self.snapshot.failed = true;
        }
    }

    fn receive(&mut self, state: DesktopChannelState) {
        let own_save_failure = self.snapshot.pending.is_some()
            || self.snapshot.notice.map(|notice| notice.outcome)
                == Some(ChannelNoticeOutcome::Uncertain);
        let previous_error = self.snapshot.state.as_ref().and_then(|state| state.error);
        let notify = !own_save_failure
            && state.error.is_some()
            && state.error != Some(DesktopChannelError::Cleanup)
            && state.error != previous_error;
        self.snapshot.state = Some(state);
        self.snapshot.failed = false;
        if notify {
            self.sequence = self.sequence.saturating_add(1);
            self.snapshot.notice = Some(ChannelNotice {
                sequence: self.sequence,
                outcome: ChannelNoticeOutcome::Configuration,
            });
        }
    }

    /// Begin one optimistic selection. The returned revision must be supplied
    /// to [`Self::finish_select`] so a subscription update wins the race exactly
    /// as in the TypeScript source.
    pub fn begin_select(&mut self, channel: DesktopUpdateChannel) -> Option<u64> {
        if !self.live || self.snapshot.pending.is_some() {
            return None;
        }
        if self.snapshot.state.as_ref().is_some_and(|state| {
            state.channel == Some(channel) && state.error.is_none() && !state.changing
        }) {
            return None;
        }
        let revision = self.revision;
        self.snapshot.notice = None;
        self.snapshot.pending = Some(channel);
        Some(revision)
    }

    pub fn finish_select(&mut self, revision: u64, result: Option<DesktopChannelChangeResult>) {
        if !self.live {
            return;
        }
        let accept = result.is_some() && revision == self.revision;
        if accept {
            self.revision = self.revision.saturating_add(1);
        }
        self.snapshot.pending = None;
        let outcome = match &result {
            Some(DesktopChannelChangeResult::Unchanged { .. }) => None,
            Some(DesktopChannelChangeResult::Applied { .. }) => Some(ChannelNoticeOutcome::Applied),
            Some(DesktopChannelChangeResult::Failed { reason, .. }) => Some(match reason {
                DesktopChannelChangeFailure::Save => ChannelNoticeOutcome::Save,
                DesktopChannelChangeFailure::Format => ChannelNoticeOutcome::Format,
                DesktopChannelChangeFailure::Permission => ChannelNoticeOutcome::Permission,
                DesktopChannelChangeFailure::Apply => ChannelNoticeOutcome::Apply,
                DesktopChannelChangeFailure::Uncertain => ChannelNoticeOutcome::Uncertain,
            }),
            None => Some(ChannelNoticeOutcome::Save),
        };
        if accept {
            if let Some(result) = result {
                let state = match result {
                    DesktopChannelChangeResult::Applied { state }
                    | DesktopChannelChangeResult::Unchanged { state }
                    | DesktopChannelChangeResult::Failed { state, .. } => state,
                };
                self.snapshot.state = Some(state);
                self.snapshot.failed = false;
            }
        }
        if let Some(outcome) = outcome {
            self.sequence = self.sequence.saturating_add(1);
            self.snapshot.notice = Some(ChannelNotice {
                sequence: self.sequence,
                outcome,
            });
        }
    }

    pub fn dismiss_notice(&mut self, sequence: u64) {
        if self.snapshot.notice.map(|notice| notice.sequence) == Some(sequence) {
            self.snapshot.notice = None;
        }
    }

    pub fn dispose(&mut self) {
        self.live = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(channel: DesktopUpdateChannel) -> DesktopChannelState {
        DesktopChannelState {
            channel: Some(channel),
            packaged_channel: DesktopUpdateChannel::Stable,
            changing: false,
            error: None,
        }
    }

    #[test]
    fn unchanged_current_selection_is_not_a_write() {
        let mut source = DesktopChannelSource::new();
        source.finish_initial_read(state(DesktopUpdateChannel::Stable));
        assert!(source.begin_select(DesktopUpdateChannel::Stable).is_none());
    }

    #[test]
    fn failed_ipc_produces_save_notice_and_clears_pending() {
        let mut source = DesktopChannelSource::new();
        source.finish_initial_read(state(DesktopUpdateChannel::Stable));
        let revision = source
            .begin_select(DesktopUpdateChannel::Nightly)
            .expect("selection admitted");
        assert_eq!(source.snapshot.pending, Some(DesktopUpdateChannel::Nightly));
        source.finish_select(revision, None);
        assert_eq!(source.snapshot.pending, None);
        assert_eq!(
            source.snapshot.notice.map(|notice| notice.outcome),
            Some(ChannelNoticeOutcome::Save)
        );
    }

    #[test]
    fn cleanup_errors_do_not_raise_configuration_toast() {
        let mut source = DesktopChannelSource::new();
        let mut next = state(DesktopUpdateChannel::Stable);
        next.error = Some(DesktopChannelError::Cleanup);
        source.receive_subscription_state(next.clone());
        assert!(source.snapshot.notice.is_none());
        next.error = Some(DesktopChannelError::Format);
        source.receive_subscription_state(next);
        assert_eq!(
            source.snapshot.notice.map(|notice| notice.outcome),
            Some(ChannelNoticeOutcome::Configuration)
        );
    }
}
