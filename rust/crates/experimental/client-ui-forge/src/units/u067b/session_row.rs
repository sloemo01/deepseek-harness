//! Session-row forge glyph facts.

use crate::units::u044::types::ChecksRollup;
use crate::units::u048a::status::ChangeRequestTone;
use crate::units::u067c::session_list::SessionListChangeRequest;

pub fn checks_label_key(checks: ChecksRollup) -> Option<&'static str> {
    match checks {
        ChecksRollup::Pending => Some("change.ci.running"),
        ChecksRollup::Success => Some("change.ci.passed"),
        ChecksRollup::Failure => Some("change.ci.failedUnlisted"),
        ChecksRollup::None => None,
    }
}

/// Checks a row shows: none for merged, closed, or not-yet-polled change requests.
pub fn row_checks(entry: &SessionListChangeRequest) -> ChecksRollup {
    if entry.state.is_none()
        || matches!(
            entry.tone,
            ChangeRequestTone::Merged | ChangeRequestTone::Closed
        )
    {
        return ChecksRollup::None;
    }
    entry
        .state
        .as_ref()
        .map_or(ChecksRollup::None, |state| state.checks_rollup)
}

/// Name state and checks as one line.
pub fn state_line(
    entry: &SessionListChangeRequest,
    mut t: impl FnMut(&str, &[(&str, &str)]) -> String,
) -> String {
    let state = t(entry.tone.label_key(), &[]);
    let checks = row_checks(entry);
    match checks_label_key(checks) {
        None => state,
        Some(key) => {
            let checks_text = t(key, &[]);
            t(
                "list.stateChecks",
                &[("state", &state), ("checks", &checks_text)],
            )
        }
    }
}
