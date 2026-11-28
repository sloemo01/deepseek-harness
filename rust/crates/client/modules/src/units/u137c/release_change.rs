//! Which Host graphs a page may apply: only graphs of the release the page booted from.

use std::sync::{Arc, Mutex};

use super::manifest::WebBootRelease;
use super::notify::notify_subscribers;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientReleaseChange {
    pub page: Option<WebBootRelease>,
    pub previous: Option<WebBootRelease>,
    pub host: Option<WebBootRelease>,
}

/// Release identity is exactly the two wire fields, including both-absent.
pub fn same_release(left: Option<&WebBootRelease>, right: Option<&WebBootRelease>) -> bool {
    left.and_then(|left| right.map(|right| (left, right)))
        .is_some_and(|(left, right)| left.version == right.version && left.commit == right.commit)
        || (left.is_none() && right.is_none())
}

fn describe_release(release: Option<&WebBootRelease>) -> String {
    release.map_or_else(
        || "none".to_owned(),
        |release| serde_json::to_string(release).expect("release serializes"),
    )
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// Tracks the connected Host's release against the page's boot release.
pub struct ReleaseChangeGate {
    page: Option<WebBootRelease>,
    host: Mutex<Option<WebBootRelease>>,
    dismissed: Mutex<Option<Option<WebBootRelease>>>,
    snapshot: Mutex<Option<ClientReleaseChange>>,
    listeners: Arc<Mutex<Vec<Listener>>>,
}

impl ReleaseChangeGate {
    pub fn new(page: Option<WebBootRelease>) -> Self {
        Self {
            host: Mutex::new(page.clone()),
            page,
            dismissed: Mutex::new(None),
            snapshot: Mutex::new(None),
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let listener: Listener = Arc::new(listener);
        self.listeners
            .lock()
            .expect("release listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.listeners);
        move || {
            listeners
                .lock()
                .expect("release listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    /// Remove all subscribers whose Arc identity matches a prior subscriber.
    pub fn unsubscribe_all(&self) {
        self.listeners
            .lock()
            .expect("release listeners poisoned")
            .clear();
    }

    pub fn change(&self) -> Option<ClientReleaseChange> {
        self.snapshot.lock().expect("release gate poisoned").clone()
    }

    pub fn matches(&self) -> bool {
        same_release(
            self.host.lock().expect("release gate poisoned").as_ref(),
            self.page.as_ref(),
        )
    }

    pub fn observe(&self, release: Option<WebBootRelease>) -> bool {
        let previous = {
            let mut host = self.host.lock().expect("release gate poisoned");
            std::mem::replace(&mut *host, release.clone())
        };
        let quiet = self.matches()
            || self
                .dismissed
                .lock()
                .expect("release gate poisoned")
                .as_ref()
                == Some(&release);
        if quiet {
            if self.change().is_some() {
                self.publish(None);
            }
        } else if self.change().as_ref().map(|change| &change.host) != Some(&release) {
            dsh_ui_prelude::tracing::warn!(
                "client-modules: Host release changed from {} to {}; plugin updates pause until this page reloads",
                describe_release(previous.as_ref()),
                describe_release(release.as_ref())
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
        if self.change().is_none() {
            return;
        }
        *self.dismissed.lock().expect("release gate poisoned") =
            Some(self.host.lock().expect("release gate poisoned").clone());
        self.publish(None);
    }

    fn publish(&self, snapshot: Option<ClientReleaseChange>) {
        *self.snapshot.lock().expect("release gate poisoned") = snapshot;
        notify_subscribers(
            &self
                .listeners
                .lock()
                .expect("release listeners poisoned")
                .clone(),
            "release change",
        );
    }
}
