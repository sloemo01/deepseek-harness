//! Action-toast presentation facts.

use crate::units::u048a::source::{ActionNotice, NoticeTone};

/// Full-opacity hold of a notice that offers undo, long enough to reach the action.
pub const UNDO_HOLD_MS: u64 = 6000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionToastPresentation {
    Hidden,
    SuccessUndo {
        text: String,
        undo_label: String,
        seq: u64,
        hold_ms: u64,
    },
    Success {
        text: String,
        seq: u64,
    },
    Failure {
        text: String,
        seq: u64,
    },
}

pub fn action_toast_presentation(
    notice: Option<&ActionNotice>,
    mut t: impl FnMut(&str, &[(&str, &str)]) -> String,
) -> ActionToastPresentation {
    let Some(notice) = notice else {
        return ActionToastPresentation::Hidden;
    };
    let params: Vec<(&str, &str)> = notice
        .params
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let text = t(&notice.key, &params);
    match (notice.tone.clone(), notice.undo) {
        (NoticeTone::Success, true) => ActionToastPresentation::SuccessUndo {
            text,
            undo_label: t("toast.undo", &[]),
            seq: notice.seq,
            hold_ms: UNDO_HOLD_MS,
        },
        (NoticeTone::Success, false) => ActionToastPresentation::Success {
            text,
            seq: notice.seq,
        },
        (NoticeTone::Failure, _) => ActionToastPresentation::Failure {
            text,
            seq: notice.seq,
        },
    }
}
