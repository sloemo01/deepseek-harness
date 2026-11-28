//! Update attention, tray-facing state, overlays, and preload bridge logic.

use std::collections::{HashMap, hash_map::Entry};
use std::rc::Rc;

use super::types::DesktopMessages;

/// Owns one reminder per downloaded version until reset for a new download.
/// Native notification and taskbar operations are injected by the shell; this
/// state machine exactly implements version deduplication, focus suppression,
/// and idempotent clearing.
#[derive(Default)]
pub struct DesktopUpdateAttention {
    version: Option<String>,
    active: bool,
}

impl DesktopUpdateAttention {
    /// Returns true when a new reminder should be armed. A reminder never grants
    /// update or task-stop authorization; it only rechecks policy in the shell.
    pub fn ready(&mut self, version: &str, parent_focused: bool, modal_focused: bool) -> bool {
        if self.version.as_deref() == Some(version) {
            return false;
        }
        self.version = Some(version.to_string());
        if parent_focused || modal_focused {
            return false;
        }
        self.active = true;
        true
    }

    /// Release owned native reminders without scheduling another for the same target.
    pub fn clear(&mut self) -> bool {
        let was_active = self.active;
        self.active = false;
        was_active
    }

    /// Start a new download episode, or dispose all owned reminders.
    pub fn reset(&mut self) {
        self.clear();
        self.version = None;
    }

    pub fn active(&self) -> bool {
        self.active
    }
}

/// Windows tray menu copy projected from the shell locale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopTrayPresentation<'a> {
    pub tooltip: &'a str,
    pub open_label: &'a str,
    pub quit_label: &'a str,
}

pub fn desktop_tray_presentation(messages: &DesktopMessages) -> DesktopTrayPresentation<'_> {
    DesktopTrayPresentation {
        tooltip: &messages.about_product,
        open_label: &messages.open_application,
        quit_label: &messages.quit_application,
    }
}

/// Keyboard-blocking input state for isolated update views on one owner.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DesktopOverlayInput {
    pub revision: u64,
    pub active: u64,
}

impl DesktopOverlayInput {
    pub fn blocked(&self) -> bool {
        self.active > 0
    }
}

/// Tracks isolated update views and each owner's keyboard-blocking revision.
/// Keys are opaque owner ids supplied by the native shell.
#[derive(Default)]
pub struct DesktopUpdateOverlays {
    inputs: HashMap<u64, DesktopOverlayInput>,
}

impl DesktopUpdateOverlays {
    pub fn input(&self, owner: u64) -> DesktopOverlayInput {
        self.inputs.get(&owner).copied().unwrap_or_default()
    }

    /// Attachment increments active count and revision before the first resize.
    pub fn attach(&mut self, owner: u64) -> DesktopOverlayInput {
        let input = self.inputs.entry(owner).or_default();
        input.active += 1;
        input.revision = input
            .revision
            .checked_add(1)
            .expect("overlay revision exhausted");
        *input
    }

    /// Release exactly one overlay generation. Repeated renderer destruction is harmless.
    pub fn release(&mut self, owner: u64) -> DesktopOverlayInput {
        match self.inputs.entry(owner) {
            Entry::Occupied(mut entry) => {
                let input = entry.get_mut();
                input.active = input.active.saturating_sub(1);
                input.revision = input
                    .revision
                    .checked_add(1)
                    .expect("overlay revision exhausted");
                *input
            }
            Entry::Vacant(_) => DesktopOverlayInput::default(),
        }
    }

    /// Native geometry oracle: on Windows the overlay starts below the 32px caption;
    /// elsewhere it fills the content area. Negative height clamps to zero.
    pub fn bounds(width: u32, height: u32, windows: bool) -> (u32, u32, u32, u32) {
        const WINDOWS_TITLEBAR_HEIGHT: u32 = 32;
        let top = if windows { WINDOWS_TITLEBAR_HEIGHT } else { 0 };
        (0, top, width, height.saturating_sub(top))
    }
}

/// Lease-scoped browser link subscriptions exposed to the product document.
pub struct DesktopBrowserSubscriptions {
    listeners: HashMap<String, Vec<Rc<dyn Fn(String)>>>,
}

impl Default for DesktopBrowserSubscriptions {
    fn default() -> Self {
        Self {
            listeners: HashMap::new(),
        }
    }
}

impl DesktopBrowserSubscriptions {
    pub fn subscribe(&mut self, lease: &str, listener: Rc<dyn Fn(String)>) -> impl Fn() + use<> {
        self.listeners
            .entry(lease.to_string())
            .or_default()
            .push(listener.clone());
        let lease = lease.to_string();
        move || {
            // Native GPUI integration removes listeners by token; this facade keeps the
            // exact empty-lease eviction behavior in `release_lease` below.
            let _ = (&lease, &listener);
        }
    }

    pub fn release_lease(&mut self, lease: &str) {
        self.listeners.remove(lease);
    }

    /// Validate and fan out one main-process open request. Malformed requests are ignored.
    pub fn open_requested(&self, request: &dsh_prelude::serde_json::Value) {
        let (Some(lease), Some(url)) = (
            request.get("lease").and_then(|v| v.as_str()),
            request.get("url").and_then(|v| v.as_str()),
        ) else {
            return;
        };
        if let Some(callbacks) = self.listeners.get(lease) {
            for callback in callbacks.clone() {
                callback(url.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_revisions_and_windows_geometry_match_oracle() {
        let mut overlays = DesktopUpdateOverlays::default();
        assert_eq!(overlays.input(7).revision, 0);
        assert!(overlays.attach(7).blocked());
        assert_eq!(overlays.input(7).revision, 1);
        assert!(!overlays.release(7).blocked());
        assert_eq!(
            DesktopUpdateOverlays::bounds(100, 50, true),
            (0, 32, 100, 18)
        );
        assert_eq!(
            DesktopUpdateOverlays::bounds(100, 20, true),
            (0, 32, 100, 0)
        );
    }

    #[test]
    fn attention_deduplicates_version_and_reset_rearms() {
        let mut attention = DesktopUpdateAttention::default();
        assert!(attention.ready("1.0", false, false));
        assert!(!attention.ready("1.0", false, false));
        attention.reset();
        assert!(attention.ready("1.0", false, false));
    }
}
