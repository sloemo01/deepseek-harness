//! Host release-change extraction and transition identity for the native shell.

use dsh_prelude::serde_json::Value;
use std::sync::Mutex;

/// Release identity published by the Host boot manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBootRelease {
    pub version: String,
    pub commit: Option<String>,
}

/// One Host release transition relevant to this native client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientReleaseChange {
    pub page: Option<WebBootRelease>,
    pub previous: Option<WebBootRelease>,
    pub host: Option<WebBootRelease>,
}

fn same_release(left: Option<&WebBootRelease>, right: Option<&WebBootRelease>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.version == right.version && left.commit == right.commit,
        (None, None) => true,
        _ => false,
    }
}

/// Build metadata compiled into the native client. Absence is meaningful and
/// suppresses both the version row and page-release comparison, matching the
/// Web partial-build contract.
pub fn client_build_version() -> Option<&'static str> {
    option_env!("DSH_CLIENT_VERSION").filter(|version| !version.is_empty())
}

pub fn client_build_commit() -> Option<&'static str> {
    option_env!("DSH_CLIENT_COMMIT").filter(|commit| !commit.is_empty())
}

pub fn client_boot_release() -> Option<WebBootRelease> {
    client_build_version().map(|version| WebBootRelease {
        version: version.to_owned(),
        commit: client_build_commit().map(str::to_owned),
    })
}

/// Extract the Host-published boot release from structured index injections.
pub fn host_release_from_injections(injections: &[Value]) -> Option<WebBootRelease> {
    let boot = injections.iter().find_map(|injection| {
        (injection.get("kind").and_then(Value::as_str) == Some("global")
            && injection.get("name").and_then(Value::as_str) == Some("__DSH_BOOT__"))
        .then(|| injection.get("value"))?
    })?;
    let release = boot.get("release")?;
    let version = release.get("version").and_then(Value::as_str)?;
    let commit = release.get("commit").and_then(Value::as_str);
    Some(WebBootRelease {
        version: version.to_owned(),
        commit: commit.map(str::to_owned),
    })
}

/// Native shell adapter for the client module release gate semantics.
pub struct HostReleaseTracker {
    page: Option<WebBootRelease>,
    host: Mutex<Option<WebBootRelease>>,
    dismissed: Mutex<Option<Option<WebBootRelease>>>,
    snapshot: Mutex<Option<ClientReleaseChange>>,
}

impl HostReleaseTracker {
    pub fn new() -> Self {
        let page = client_boot_release();
        Self {
            host: Mutex::new(page.clone()),
            page,
            dismissed: Mutex::new(None),
            snapshot: Mutex::new(None),
        }
    }

    pub fn observe(&self, release: Option<WebBootRelease>) {
        let previous = {
            let mut host = self.host.lock().expect("host release tracker poisoned");
            std::mem::replace(&mut *host, release.clone())
        };
        let matches = same_release(
            self.host
                .lock()
                .expect("host release tracker poisoned")
                .as_ref(),
            self.page.as_ref(),
        );
        let quiet = matches
            || self
                .dismissed
                .lock()
                .expect("host release tracker poisoned")
                .as_ref()
                == Some(&release);
        let next = if quiet {
            None
        } else if self.change().as_ref().map(|change| &change.host) == Some(&release) {
            return;
        } else {
            Some(ClientReleaseChange {
                page: self.page.clone(),
                previous,
                host: release,
            })
        };
        *self.snapshot.lock().expect("host release tracker poisoned") = next;
    }

    pub fn change(&self) -> Option<ClientReleaseChange> {
        self.snapshot
            .lock()
            .expect("host release tracker poisoned")
            .clone()
    }

    pub fn dismiss(&self) {
        if self.change().is_none() {
            return;
        }
        *self
            .dismissed
            .lock()
            .expect("host release tracker poisoned") = Some(
            self.host
                .lock()
                .expect("host release tracker poisoned")
                .clone(),
        );
        *self.snapshot.lock().expect("host release tracker poisoned") = None;
    }
}

/// Name both ends of one release transition: versions when those differ,
/// otherwise commits. Missing fields use localized unknown copy at render time.
pub fn transition_text(
    from: Option<&WebBootRelease>,
    to: Option<&WebBootRelease>,
    unknown: &str,
) -> (String, String) {
    let use_version = from.map(|release| &release.version) != to.map(|release| &release.version);
    if use_version {
        (
            from.map(|release| release.version.clone())
                .unwrap_or_else(|| unknown.to_owned()),
            to.map(|release| release.version.clone())
                .unwrap_or_else(|| unknown.to_owned()),
        )
    } else {
        (
            from.and_then(|release| release.commit.clone())
                .unwrap_or_else(|| unknown.to_owned()),
            to.and_then(|release| release.commit.clone())
                .unwrap_or_else(|| unknown.to_owned()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn injections_yield_exact_boot_release_fields() {
        let injections = vec![
            json!({"kind":"global","name":"__DSH_BOOT__","value":{"release":{"version":"1.2.3","commit":"abc"}}}),
        ];
        let release = host_release_from_injections(&injections).expect("boot release");
        assert_eq!(release.version, "1.2.3");
        assert_eq!(release.commit.as_deref(), Some("abc"));
    }

    #[test]
    fn transition_prefers_commit_only_when_versions_match() {
        let from = WebBootRelease {
            version: "1".into(),
            commit: Some("a".into()),
        };
        let to = WebBootRelease {
            version: "1".into(),
            commit: Some("b".into()),
        };
        assert_eq!(
            transition_text(Some(&from), Some(&to), "?"),
            ("a".into(), "b".into())
        );
        let to = WebBootRelease {
            version: "2".into(),
            commit: Some("b".into()),
        };
        assert_eq!(
            transition_text(Some(&from), Some(&to), "?"),
            ("1".into(), "2".into())
        );
    }
}
