//! Host release-change prompt behavior (`HostReleasePrompt.tsx`).

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::Locale;

use crate::units::u158c::copy;

/// Host release identity; two releases are the same when both fields are equal.
///
/// Narrow facade for `dsh-client-modules`' `WebBootRelease`, owned by the
/// module-system lane. `version` is mandatory when a release object exists;
/// `commit` is absent when the build recorded none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WebBootRelease {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// The connected Host serves another release than the page booted from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ClientReleaseChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<WebBootRelease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<WebBootRelease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<WebBootRelease>,
}

/// Name both ends of one release transition: their versions when those differ,
/// otherwise their commits.
pub fn transition_text(
    from: Option<&WebBootRelease>,
    to: Option<&WebBootRelease>,
    unknown: &str,
) -> (String, String) {
    let use_version =
        from.map(|release| release.version.as_str()) != to.map(|release| release.version.as_str());
    if use_version {
        (
            from.map(|release| release.version.clone())
                .unwrap_or_else(|| unknown.into()),
            to.map(|release| release.version.clone())
                .unwrap_or_else(|| unknown.into()),
        )
    } else {
        (
            from.and_then(|release| release.commit.clone())
                .unwrap_or_else(|| unknown.into()),
            to.and_then(|release| release.commit.clone())
                .unwrap_or_else(|| unknown.into()),
        )
    }
}

/// One labelled transition row. Completed transitions fade their start;
/// pending transitions fade their end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseTransition {
    pub label: String,
    pub from: String,
    pub to: String,
    pub done: bool,
}

/// Full copy model of the modal while a release change is announced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostReleasePromptModel {
    pub title: String,
    pub description: String,
    pub close_label: String,
    pub later: String,
    pub reload: String,
    pub service: ReleaseTransition,
    pub page: ReleaseTransition,
}

/// Exact release-change projection; absence of a change renders nothing.
pub fn host_release_prompt_model(
    change: Option<&ClientReleaseChange>,
    locale: Locale,
) -> Option<HostReleasePromptModel> {
    let change = change?;
    let unknown = copy(locale, "hostRelease.unknown");
    let (service_from, service_to) =
        transition_text(change.previous.as_ref(), change.host.as_ref(), &unknown);
    let (page_from, page_to) =
        transition_text(change.page.as_ref(), change.host.as_ref(), &unknown);
    Some(HostReleasePromptModel {
        title: copy(locale, "hostRelease.title"),
        description: copy(locale, "hostRelease.description"),
        close_label: copy(locale, "hostRelease.later"),
        later: copy(locale, "hostRelease.later"),
        reload: copy(locale, "hostRelease.reload"),
        service: ReleaseTransition {
            label: copy(locale, "hostRelease.service"),
            from: service_from,
            to: service_to,
            done: true,
        },
        page: ReleaseTransition {
            label: copy(locale, "hostRelease.page"),
            from: page_from,
            to: page_to,
            done: false,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, commit: Option<&str>) -> WebBootRelease {
        WebBootRelease {
            version: version.into(),
            commit: commit.map(str::to_owned),
        }
    }

    #[test]
    fn transition_uses_version_only_when_versions_differ() {
        let a = release("1", Some("aaa"));
        let b = release("2", Some("bbb"));
        assert_eq!(
            transition_text(Some(&a), Some(&b), "?"),
            ("1".into(), "2".into())
        );
        let b_same = release("1", Some("bbb"));
        assert_eq!(
            transition_text(Some(&a), Some(&b_same), "?"),
            ("aaa".into(), "bbb".into())
        );
        assert_eq!(
            transition_text(None, Some(&b), "?"),
            ("?".into(), "2".into())
        );
        assert_eq!(transition_text(None, None, "?"), ("?".into(), "?".into()));
    }

    #[test]
    fn prompt_has_completed_service_and_pending_page_rows() {
        let change = ClientReleaseChange {
            page: Some(release("1.0", Some("page"))),
            previous: Some(release("1.1", Some("old"))),
            host: Some(release("1.2", Some("new"))),
        };
        let model = host_release_prompt_model(Some(&change), Locale::En).unwrap();
        assert_eq!(model.service.from, "1.1");
        assert_eq!(model.service.to, "1.2");
        assert!(model.service.done);
        assert_eq!(model.page.from, "1.0");
        assert_eq!(model.page.to, "1.2");
        assert!(!model.page.done);
        assert!(host_release_prompt_model(None, Locale::En).is_none());
    }
}
