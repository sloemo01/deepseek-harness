//! Window ownership, directory-dialog coalescing, and microphone permission policy.

use std::collections::HashSet;

use url::Url;

/// Returns true only for the primary local application frame.
pub fn application_frame(url: &str) -> bool {
    Url::parse(url)
        .map(|parsed| parsed.scheme() == "dsh-app" && parsed.host_str() == Some("app"))
        .unwrap_or(false)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopOperatingSystem {
    MacOs,
    Windows,
    Linux,
    Other,
}

impl DesktopOperatingSystem {
    pub const fn is_macos(self) -> bool {
        matches!(self, Self::MacOs)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaAccessStatus {
    Granted,
    Denied,
    NotDetermined,
    Restricted,
    Unknown,
}

/// Facts checked by Electron's permission-check handler for a media request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaPermissionCheck {
    pub contents_is_primary: bool,
    pub has_contents: bool,
    pub is_main_frame: bool,
    pub origin: String,
    pub media_type: Option<String>,
    pub os: DesktopOperatingSystem,
    pub macos_access: MediaAccessStatus,
}

/// Permission-check policy. Non-media permissions retain the platform default and are
/// outside this function; callers invoke it only after selecting `permission === "media"`.
pub fn check_microphone_permission(check: &MediaPermissionCheck) -> bool {
    check.has_contents
        && check.contents_is_primary
        && check.is_main_frame
        && application_frame(&check.origin)
        && check.media_type.as_deref() == Some("audio")
        && (!check.os.is_macos() || check.macos_access == MediaAccessStatus::Granted)
}

/// Facts checked by the permission-request handler.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaPermissionRequest {
    pub contents_is_primary: bool,
    pub is_main_frame: bool,
    pub requesting_url: String,
    pub media_types: Vec<String>,
    pub os: DesktopOperatingSystem,
}

/// Synchronous outcome of a media permission request. On macOS an otherwise valid
/// request must ask the operating system; the callback resolves only after that answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaPermissionDecision {
    Allow,
    Deny,
    AskOperatingSystem,
}

pub fn decide_microphone_permission(request: &MediaPermissionRequest) -> MediaPermissionDecision {
    let allowed = request.contents_is_primary
        && request.is_main_frame
        && application_frame(&request.requesting_url)
        && request.media_types.len() == 1
        && request.media_types[0] == "audio";
    if !allowed {
        MediaPermissionDecision::Deny
    } else if request.os.is_macos() {
        MediaPermissionDecision::AskOperatingSystem
    } else {
        MediaPermissionDecision::Allow
    }
}

/// Window identity and frame ownership facts supplied by the native shell at the IPC boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryPickerWindowFacts {
    pub window_id: u64,
    pub destroyed: bool,
    pub minimized: bool,
    pub event_sender_is_window_contents: bool,
    pub event_sender_is_main_frame: bool,
    pub sender_frame_url: String,
}

/// Validate the exact sender ownership requirements of the directory-picker handler.
pub fn validate_directory_picker_sender(
    facts: &DirectoryPickerWindowFacts,
) -> Result<(), &'static str> {
    if facts.destroyed
        || !facts.event_sender_is_window_contents
        || !facts.event_sender_is_main_frame
    {
        return Err("dsh desktop: rejected directory picker from an unowned renderer");
    }
    match Url::parse(&facts.sender_frame_url) {
        Ok(url) if url.scheme() == "dsh-app" && url.host_str() == Some("app") => Ok(()),
        _ => Err("dsh desktop: rejected IPC from an unowned renderer"),
    }
}

/// State machine that coalesces concurrent directory-picker requests per window. The
/// native shell performs the actual platform dialog; this type preserves the oracle's
/// single pending operation and cleanup lifecycle.
#[derive(Default)]
pub struct DirectoryPickerCoordinator {
    pending: HashSet<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryPickerBegin {
    Start,
    JoinExisting,
}

impl DirectoryPickerCoordinator {
    pub fn begin(&mut self, window_id: u64) -> DirectoryPickerBegin {
        if self.pending.insert(window_id) {
            DirectoryPickerBegin::Start
        } else {
            DirectoryPickerBegin::JoinExisting
        }
    }

    /// Must run in the dialog operation's `finally` path, including cancellation and failure.
    pub fn finish(&mut self, window_id: u64) {
        self.pending.remove(&window_id);
    }

    pub fn is_pending(&self, window_id: u64) -> bool {
        self.pending.contains(&window_id)
    }
}

/// Exact foregrounding order before opening the platform directory dialog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryPickerWindowAction {
    Restore,
    Show,
    Focus,
}

pub fn directory_picker_foreground_actions(minimized: bool) -> Vec<DirectoryPickerWindowAction> {
    let mut actions = Vec::with_capacity(3);
    if minimized {
        actions.push(DirectoryPickerWindowAction::Restore);
    }
    actions.push(DirectoryPickerWindowAction::Show);
    actions.push(DirectoryPickerWindowAction::Focus);
    actions
}

/// Convert a native open-directory panel result to the wire result. Destruction after
/// the panel resolves is equivalent to cancellation.
pub fn directory_picker_result(
    destroyed: bool,
    canceled: bool,
    first_path: Option<String>,
) -> Option<String> {
    if destroyed || canceled {
        None
    } else {
        first_path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_frame_requires_local_app_origin() {
        assert!(application_frame("dsh-app://app/index.html"));
        assert!(!application_frame("dsh-app://shell/index.html"));
        assert!(!application_frame("https://app/"));
        assert!(!application_frame("not a url"));
    }

    #[test]
    fn directory_picker_coalesces_by_window() {
        let mut coordinator = DirectoryPickerCoordinator::default();
        assert_eq!(coordinator.begin(1), DirectoryPickerBegin::Start);
        assert_eq!(coordinator.begin(1), DirectoryPickerBegin::JoinExisting);
        assert_eq!(coordinator.begin(2), DirectoryPickerBegin::Start);
        coordinator.finish(1);
        assert_eq!(coordinator.begin(1), DirectoryPickerBegin::Start);
    }
}
