//! Ownership and fixed isolation policy for sidebar browser guests.
//!
//! Electron's `WebContents` events do not exist in the native GPUI shell. This module implements
//! the complete lease, partition, navigation, network, and preference policy in a platform-neutral
//! form keyed by opaque native owner/guest ids. The render adapter is responsible only for mapping
//! native webview lifecycle events onto these methods; it must not reimplement policy.

use std::collections::HashMap;

use dsh_prelude::uuid::Uuid;
use url::Url;

pub type NativeContentsId = u64;
pub type DesktopBrowserLeaseId = String;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopBrowserReservation {
    pub lease: DesktopBrowserLeaseId,
    pub partition: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuestLease {
    pub owner: NativeContentsId,
    pub partition: String,
    pub attached: bool,
    pub guest: Option<NativeContentsId>,
}

/// Fixed guest web preferences from the TypeScript `will-attach-webview` handler.
/// They are data here so a native webview implementation can enforce the same sandbox boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrowserGuestPreferences {
    pub partition: String,
    pub node_integration: bool,
    pub node_integration_in_worker: bool,
    pub node_integration_in_sub_frames: bool,
    pub context_isolation: bool,
    pub sandbox: bool,
    pub web_security: bool,
    pub allow_running_insecure_content: bool,
    pub webview_tag: bool,
    pub plugins: bool,
    pub navigate_on_drag_drop: bool,
    pub disable_dialogs: bool,
    pub dev_tools: bool,
}

/// Owns workspace storage partitions independently from individual tab guests.
pub struct DesktopBrowserGuests<F> {
    partitions: HashMap<String, String>,
    leases: HashMap<DesktopBrowserLeaseId, GuestLease>,
    host_url: F,
}

impl<F> DesktopBrowserGuests<F>
where
    F: Fn() -> Option<String>,
{
    pub fn new(host_url: F) -> Self {
        Self {
            partitions: HashMap::new(),
            leases: HashMap::new(),
            host_url,
        }
    }

    /// Reserve one guest in a workspace's process-lifetime partition.
    pub fn acquire(
        &mut self,
        owner: NativeContentsId,
        workspace: &str,
    ) -> Result<DesktopBrowserReservation, String> {
        if workspace.is_empty() || workspace.chars().count() > 4096 {
            return Err("desktop browser: a workspace storage identity is required".to_string());
        }
        let partition = match self.partitions.get(workspace) {
            Some(partition) => partition.clone(),
            None => {
                let partition = format!("dsh-sidebar-browser-{}", Uuid::new_v4());
                self.partitions
                    .insert(workspace.to_string(), partition.clone());
                partition
            }
        };
        let lease = Uuid::new_v4().to_string();
        self.leases.insert(
            lease.clone(),
            GuestLease {
                owner,
                partition: partition.clone(),
                attached: false,
                guest: None,
            },
        );
        Ok(DesktopBrowserReservation { lease, partition })
    }

    /// Release only a lease issued to this application window. Returns the attached guest id;
    /// the native adapter must close it and wait for destruction before considering release complete.
    pub fn release(
        &mut self,
        owner: NativeContentsId,
        id: &str,
    ) -> Result<Option<NativeContentsId>, String> {
        let Some(lease) = self.leases.get(id) else {
            return Ok(None);
        };
        if lease.owner != owner {
            return Err("desktop browser: guest belongs to another window".to_string());
        }
        let guest = lease.guest;
        self.leases.remove(id);
        Ok(guest)
    }

    /// Evaluate a native equivalent of `will-attach-webview`.
    ///
    /// `src` and `partition` are untrusted renderer inputs. Acceptance consumes the one-shot
    /// attachment right but does not bind the guest identity until `attach_guest` observes the
    /// inert `about:blank#lease` document.
    pub fn attach_preferences(
        &mut self,
        owner: NativeContentsId,
        src: &str,
        partition: &str,
        developer_build: bool,
    ) -> Option<BrowserGuestPreferences> {
        let id = src.strip_prefix("about:blank#")?;
        let lease = self.leases.get_mut(id)?;
        if lease.owner != owner || lease.attached || partition != lease.partition {
            return None;
        }
        lease.attached = true;
        Some(BrowserGuestPreferences {
            partition: lease.partition.clone(),
            node_integration: false,
            node_integration_in_worker: false,
            node_integration_in_sub_frames: false,
            context_isolation: true,
            sandbox: true,
            web_security: true,
            allow_running_insecure_content: false,
            webview_tag: false,
            plugins: false,
            navigate_on_drag_drop: false,
            disable_dialogs: true,
            dev_tools: developer_build,
        })
    }

    /// Bind the first inert about:blank document. Returns false when the guest must be closed.
    pub fn attach_guest(
        &mut self,
        owner: NativeContentsId,
        guest: NativeContentsId,
        url: &str,
    ) -> bool {
        let Some(id) = url.strip_prefix("about:blank#") else {
            return false;
        };
        let Some(lease) = self.leases.get_mut(id) else {
            return false;
        };
        if lease.owner != owner || lease.guest.is_some() {
            return false;
        }
        lease.guest = Some(guest);
        true
    }

    pub fn guest_destroyed(&mut self, guest: NativeContentsId) {
        self.leases.retain(|_, lease| lease.guest != Some(guest));
    }

    pub fn release_all_for_owner(&mut self, owner: NativeContentsId) -> Vec<NativeContentsId> {
        let ids: Vec<_> = self
            .leases
            .iter()
            .filter(|(_, lease)| lease.owner == owner)
            .map(|(id, _)| id.clone())
            .collect();
        let mut guests = Vec::new();
        for id in ids {
            if let Ok(Some(guest)) = self.release(owner, &id) {
                guests.push(guest);
            }
        }
        guests
    }

    pub fn lease(&self, id: &str) -> Option<&GuestLease> {
        self.leases.get(id)
    }

    /// Whether a main-frame navigation or redirect may proceed.
    pub fn allowed_navigation(&self, value: &str) -> bool {
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && !self.is_application_host(&url)
    }

    /// Session network filter. Non-document schemes are limited to about/data/blob; network
    /// HTTP(S)/WS(S) requests cannot contain credentials or address the private Host.
    pub fn network_request_cancelled(&self, value: &str) -> bool {
        let Ok(url) = Url::parse(value) else {
            return true;
        };
        if matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
            !url.username().is_empty() || url.password().is_some() || self.is_application_host(&url)
        } else {
            !matches!(url.scheme(), "about" | "data" | "blob")
        }
    }

    /// Popups are always denied. When this returns a URL, the owner is asked to open it itself.
    pub fn popup_forward_url(
        &self,
        owner: NativeContentsId,
        guest: NativeContentsId,
        lease_id: &str,
        url: &str,
        has_post_body: bool,
    ) -> Option<String> {
        let valid = self
            .leases
            .get(lease_id)
            .is_some_and(|lease| lease.guest == Some(guest) && lease.owner == owner);
        if valid && !has_post_body && self.allowed_navigation(url) {
            Url::parse(url).ok().map(|url| url.to_string())
        } else {
            None
        }
    }

    fn is_application_host(&self, url: &Url) -> bool {
        let Some(host) = (self.host_url)() else {
            return false;
        };
        let Ok(host) = Url::parse(&host) else {
            return false;
        };
        let loopback = matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
        );
        url.port_or_known_default() == host.port_or_known_default()
            && (url.host_str() == host.host_str() || loopback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquire_reuses_workspace_partition_and_validates_workspace() {
        let mut guests = DesktopBrowserGuests::new(|| None);
        let first = guests.acquire(1, "workspace").unwrap();
        let second = guests.acquire(1, "workspace").unwrap();
        assert_eq!(first.partition, second.partition);
        assert_ne!(first.lease, second.lease);
        assert!(first.partition.starts_with("dsh-sidebar-browser-"));
        assert_eq!(
            guests.acquire(1, "").unwrap_err(),
            "desktop browser: a workspace storage identity is required"
        );
    }

    #[test]
    fn attachment_is_single_shot_and_partition_checked() {
        let mut guests = DesktopBrowserGuests::new(|| None);
        let reservation = guests.acquire(1, "workspace").unwrap();
        let src = format!("about:blank#{}", reservation.lease);
        assert!(guests.attach_preferences(1, &src, "wrong", false).is_none());
        let preferences = guests
            .attach_preferences(1, &src, &reservation.partition, false)
            .unwrap();
        assert!(!preferences.dev_tools);
        assert!(preferences.sandbox);
        assert!(
            guests
                .attach_preferences(1, &src, &reservation.partition, false)
                .is_none()
        );
        assert!(guests.attach_guest(1, 99, &src));
        assert!(!guests.attach_guest(1, 100, &src));
    }

    #[test]
    fn navigation_rejects_credentials_and_private_host_loopback() {
        let guests = DesktopBrowserGuests::new(|| Some("http://127.0.0.1:3080".to_string()));
        assert!(guests.allowed_navigation("https://example.com/path"));
        assert!(!guests.allowed_navigation("https://user@example.com/"));
        assert!(!guests.allowed_navigation("http://localhost:3080/api"));
        assert!(!guests.allowed_navigation("file:///tmp/x"));
        assert!(guests.network_request_cancelled("ws://[::1]:3080/"));
        assert!(!guests.network_request_cancelled("data:text/plain,ok"));
    }
}
