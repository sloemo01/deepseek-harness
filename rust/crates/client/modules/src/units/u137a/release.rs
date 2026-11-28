//! Which Host graphs a page may apply: only graphs of the release the page booted from.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebBootRelease {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientReleaseChange {
    pub page: Option<WebBootRelease>,
    pub previous: Option<WebBootRelease>,
    pub host: Option<WebBootRelease>,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

pub struct ReleaseChangeGate {
    page: Option<WebBootRelease>,
    host: Mutex<Option<WebBootRelease>>,
    dismissed: Mutex<Option<Option<WebBootRelease>>>,
    snapshot: Mutex<Option<ClientReleaseChange>>,
    listeners: Mutex<Vec<Listener>>,
}

impl ReleaseChangeGate {
    pub fn new(page: Option<WebBootRelease>) -> Self {
        Self {
            host: Mutex::new(page.clone()),
            page,
            dismissed: Mutex::new(None),
            snapshot: Mutex::new(None),
            listeners: Mutex::new(Vec::new()),
        }
    }
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) {
        self.listeners
            .lock()
            .expect("release listeners poisoned")
            .push(Arc::new(listener));
    }
    pub fn snapshot(&self) -> Option<ClientReleaseChange> {
        self.snapshot.lock().expect("release gate poisoned").clone()
    }
    pub fn matches(&self) -> bool {
        *self.host.lock().expect("release gate poisoned") == self.page
    }
    pub fn observe(&self, release: Option<WebBootRelease>) -> bool {
        let previous = {
            let mut host = self.host.lock().expect("release gate poisoned");
            let previous = host.clone();
            *host = release.clone();
            previous
        };
        let quiet = self.matches()
            || self
                .dismissed
                .lock()
                .expect("release gate poisoned")
                .as_ref()
                == Some(&release);
        if quiet {
            self.publish(None);
        } else if self.snapshot().as_ref().map(|change| &change.host) != Some(&release) {
            dsh_ui_prelude::tracing::warn!(
                "client-modules: Host release changed; plugin updates pause until this page reloads"
            );
            self.publish(Some(ClientReleaseChange {
                page: self.page.clone(),
                previous,
                host: release,
            }));
        }
        self.matches()
    }
    pub fn dismiss(&self) {
        if self.snapshot().is_none() {
            return;
        }
        *self.dismissed.lock().expect("release gate poisoned") =
            Some(self.host.lock().expect("release gate poisoned").clone());
        self.publish(None);
    }
    fn publish(&self, snapshot: Option<ClientReleaseChange>) {
        *self.snapshot.lock().expect("release gate poisoned") = snapshot;
        for listener in self
            .listeners
            .lock()
            .expect("release listeners poisoned")
            .clone()
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
        }
    }
}
