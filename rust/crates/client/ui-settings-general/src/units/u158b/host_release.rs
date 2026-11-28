//! Host release-change extraction and transition identity for the native shell.

use dsh_client_modules::units::u137c::{ClientReleaseChange, ReleaseChangeGate, WebBootRelease};
use dsh_prelude::serde_json::Value;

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

/// Native shell adapter over the client module system's release gate.
pub struct HostReleaseTracker {
    gate: ReleaseChangeGate,
}

impl HostReleaseTracker {
    pub fn new() -> Self {
        Self {
            gate: ReleaseChangeGate::new(client_boot_release()),
        }
    }

    pub fn observe(&self, release: Option<WebBootRelease>) {
        self.gate.observe(release);
    }

    pub fn change(&self) -> Option<ClientReleaseChange> {
        self.gate.change()
    }

    pub fn dismiss(&self) {
        self.gate.dismiss();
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
