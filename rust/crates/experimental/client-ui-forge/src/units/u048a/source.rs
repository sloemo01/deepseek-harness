//! Stream folding and action notice store independent of GPUI subscriptions.

use std::collections::HashMap;

use crate::units::u044::types::{ForgeChangeRequestListState, ForgeChangeRequestStatesFrame};

pub const HIDDEN_GRACE_MS: u64 = 30_000;

/// Fold one Host frame: baseline replaces all states; changed replaces only carried URLs.
pub fn fold_states(
    states: &HashMap<String, ForgeChangeRequestListState>,
    frame: &ForgeChangeRequestStatesFrame,
) -> HashMap<String, ForgeChangeRequestListState> {
    let mut next = match frame {
        ForgeChangeRequestStatesFrame::Baseline { .. } => HashMap::new(),
        ForgeChangeRequestStatesFrame::Changed { .. } => states.clone(),
    };
    let carried = match frame {
        ForgeChangeRequestStatesFrame::Baseline { states }
        | ForgeChangeRequestStatesFrame::Changed { states } => states,
    };
    for state in carried {
        next.insert(state.url.clone(), state.clone());
    }
    next
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Success,
    Failure,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionNotice {
    pub key: String,
    pub params: HashMap<String, String>,
    pub tone: NoticeTone,
    pub undo: bool,
    pub seq: u64,
}

/// Notice store whose increasing sequence restarts a repeated toast.
#[derive(Default)]
pub struct NoticeSource {
    notice: Option<ActionNotice>,
    seq: u64,
}

impl NoticeSource {
    pub fn snapshot(&self) -> Option<&ActionNotice> {
        self.notice.as_ref()
    }
    pub fn report(
        &mut self,
        key: &str,
        params: HashMap<String, String>,
        tone: NoticeTone,
        undo: bool,
    ) -> u64 {
        self.seq += 1;
        let seq = self.seq;
        self.notice = Some(ActionNotice {
            key: key.to_string(),
            params,
            tone,
            undo,
            seq,
        });
        seq
    }
    pub fn dismiss(&mut self) {
        self.notice = None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_restarts_sequence() {
        let mut n = NoticeSource::default();
        let a = n.report("x", Default::default(), NoticeTone::Failure, false);
        let b = n.report("x", Default::default(), NoticeTone::Failure, false);
        assert!(b > a)
    }
}
