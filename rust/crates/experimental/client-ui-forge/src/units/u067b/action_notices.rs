//! Notice routing for actions on change requests.

use std::collections::HashMap;

use crate::units::u044::types::ForgePanelChangeRequest;
use crate::units::u048a::source::{NoticeSource, NoticeTone};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
}

pub type RemoteResult<T> = Result<T, RemoteFailure>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionNoticeKeys {
    pub done: String,
    pub stale: Option<String>,
    pub failed: String,
}

/// Report one action's outcome exactly as `actionReporter` does.
pub fn report_action(
    notices: &mut NoticeSource,
    entry: &ForgePanelChangeRequest,
    result: RemoteResult<()>,
    keys: &ActionNoticeKeys,
    params: &[(&str, &str)],
    name_of: impl FnOnce(&ForgePanelChangeRequest) -> String,
) {
    let name = name_of(entry);
    let mut with_name = HashMap::from([(String::from("name"), name)]);
    for (key, value) in params {
        with_name.insert((*key).to_string(), (*value).to_string());
    }
    match result {
        Ok(()) => {
            notices.report(&keys.done, with_name, NoticeTone::Success, false);
        }
        Err(error) => {
            if keys.stale.is_some() && error.code == "forgePanel/stale-head" {
                notices.report(
                    keys.stale.as_deref().unwrap_or_default(),
                    with_name,
                    NoticeTone::Failure,
                    false,
                );
            } else if error.code == "forgePanel/action-unknown" {
                notices.report("toast.actionUnknown", with_name, NoticeTone::Failure, false);
            } else {
                notices.report(
                    &keys.failed,
                    HashMap::from([(String::from("message"), error.message)]),
                    NoticeTone::Failure,
                    false,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ForgePanelChangeRequest;

    fn entry() -> ForgePanelChangeRequest {
        ForgePanelChangeRequest {
            url: "u".into(),
            origin: crate::units::u044::types::BindingOrigin::Tracked,
            r#ref: None,
            update: None,
            forge: None,
            snapshot: None,
            review_revision: 0,
        }
    }

    #[test]
    fn stale_and_unknown_have_priority() {
        let keys = ActionNoticeKeys {
            done: "done".into(),
            stale: Some("stale".into()),
            failed: "failed".into(),
        };
        let mut notices = NoticeSource::default();
        report_action(
            &mut notices,
            &entry(),
            Err(RemoteFailure {
                code: "forgePanel/stale-head".into(),
                message: "m".into(),
            }),
            &keys,
            &[],
            |_| "PR".into(),
        );
        assert_eq!(notices.snapshot().unwrap().key, "stale");
    }
}
