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

/// Upper bound for one release identity field; longer values are not a
/// plausible Host release and are dropped rather than retained.
const RELEASE_FIELD_BUDGET: usize = 256;

fn decode_release(boot: &Value) -> Option<WebBootRelease> {
    let release = boot.get("release")?;
    let version = release.get("version").and_then(Value::as_str)?;
    if version.len() > RELEASE_FIELD_BUDGET {
        return None;
    }
    let commit = release
        .get("commit")
        .and_then(Value::as_str)
        .filter(|commit| commit.len() <= RELEASE_FIELD_BUDGET);
    Some(WebBootRelease {
        version: version.to_owned(),
        commit: commit.map(str::to_owned),
    })
}

/// Extract the Host-published boot release from structured index injections.
pub fn host_release_from_injections(injections: &[Value]) -> Option<WebBootRelease> {
    let boot = injections.iter().find_map(|injection| {
        (injection.get("kind").and_then(Value::as_str) == Some("global")
            && injection.get("name").and_then(Value::as_str) == Some("__DSH_BOOT__"))
        .then(|| injection.get("value"))?
    })?;
    decode_release(boot)
}

/// Marker of the served `__DSH_BOOT__` global row: the webserver renders the
/// structured injection as `<script>globalThis["__DSH_BOOT__"] = {json}</script>`
/// with the name JSON-escaped exactly once.
const BOOT_GLOBAL_MARKER: &str = "globalThis[\"__DSH_BOOT__\"] =";

/// Extract the Host-published boot release from served index HTML. The native
/// shell boots no module graph of its own; the release identity the Host
/// publishes in its index injections is the only Host-release signal its
/// HTTP surface carries, so the probe reads the same row the Web page reads.
pub fn host_release_from_index_html(html: &str) -> Option<WebBootRelease> {
    let start = html.find(BOOT_GLOBAL_MARKER)? + BOOT_GLOBAL_MARKER.len();
    let rest = html.get(start..)?.trim_start();
    let end = rest.find("</script")?;
    let boot: Value = dsh_prelude::serde_json::from_str(rest.get(..end)?.trim()).ok()?;
    decode_release(&boot)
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
        // A shell carrying no build identity cannot establish a mismatch, so
        // absence of the page release suppresses the comparison entirely —
        // otherwise every release-publishing Host would prompt a local build.
        let matches = self.page.is_none()
            || same_release(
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
    fn served_index_html_yields_boot_release() {
        let html = concat!(
            "<html><head><script>globalThis[\"__DSH_BOOT__\"] = ",
            "{\"rev\":\"abc\",\"release\":{\"version\":\"2.0.0\",\"commit\":\"def\"},\"entries\":[],\"batches\":[]}",
            "</script></head><body></body></html>"
        );
        let release = host_release_from_index_html(html).expect("served release");
        assert_eq!(release.version, "2.0.0");
        assert_eq!(release.commit.as_deref(), Some("def"));
    }

    #[test]
    fn served_index_html_without_release_or_row_yields_none() {
        let without_row = "<html><head></head><body>shell</body></html>";
        assert_eq!(host_release_from_index_html(without_row), None);
        let without_release = concat!(
            "<script>globalThis[\"__DSH_BOOT__\"] = ",
            "{\"rev\":\"abc\",\"entries\":[],\"batches\":[]}</script>"
        );
        assert_eq!(host_release_from_index_html(without_release), None);
    }

    #[test]
    fn served_index_html_escaped_markup_inside_strings_still_parses() {
        let html = concat!(
            "<script>globalThis[\"__DSH_BOOT__\"] = ",
            "{\"rev\":\"\\u003cb\",\"release\":{\"version\":\"1.0.0\"},\"entries\":[],\"batches\":[]}</script>"
        );
        let release = host_release_from_index_html(html).expect("escaped release");
        assert_eq!(release.version, "1.0.0");
        assert_eq!(release.commit, None);
    }

    #[test]
    fn oversized_release_fields_are_dropped() {
        let long = "x".repeat(300);
        let html = format!(
            "<script>globalThis[\"__DSH_BOOT__\"] = {{\"release\":{{\"version\":\"{long}\"}},\"entries\":[]}}</script>"
        );
        assert_eq!(host_release_from_index_html(&html), None);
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
