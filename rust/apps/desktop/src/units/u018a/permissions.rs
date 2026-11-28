//! Window ownership, directory-dialog coalescing, and microphone permission policy.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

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

/// macOS media-permission facade. Non-macOS platforms do not consult this seam for
/// request approval, exactly as Electron's oracle branch does.
pub trait MicrophoneSystemPreferences: Send + Sync {
    fn microphone_access_status(&self) -> MediaAccessStatus;
    fn ask_microphone_access(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::result::Result<bool, ()>> + Send>>;
}

/// Input supplied to the session permission-check callback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaPermissionCheckEvent {
    pub permission: String,
    pub contents_id: Option<u64>,
    pub origin: String,
    pub is_main_frame: bool,
    pub media_type: Option<String>,
}

/// Input supplied to the session permission-request callback. `media_types` is an
/// option because the oracle explicitly distinguishes an absent `mediaTypes` property
/// from an empty array.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaPermissionRequestEvent {
    pub permission: String,
    pub contents_id: u64,
    pub requesting_url: String,
    pub is_main_frame: bool,
    pub media_types: Option<Vec<String>>,
}

pub type MediaPermissionCheckHandler =
    Box<dyn Fn(&MediaPermissionCheckEvent) -> bool + Send + Sync>;
pub type MediaPermissionCallback = Box<dyn FnOnce(bool) + Send>;
pub type MediaPermissionRequestHandler =
    Box<dyn Fn(MediaPermissionRequestEvent, MediaPermissionCallback) + Send + Sync>;

/// Native session seam corresponding to Electron's two permission-handler registrations.
pub trait MicrophonePermissionSession {
    fn set_permission_check_handler(&mut self, handler: MediaPermissionCheckHandler);
    fn set_permission_request_handler(&mut self, handler: MediaPermissionRequestHandler);
}

/// Install the exact primary-window microphone policy. Other permissions retain the
/// platform default (`true`); valid macOS requests resolve only after the OS answer.
pub fn install_microphone_permissions(
    session: &mut dyn MicrophonePermissionSession,
    primary: impl Fn() -> Option<u64> + Send + Sync + 'static,
    os: DesktopOperatingSystem,
    system_preferences: Arc<dyn MicrophoneSystemPreferences>,
) {
    let primary = Arc::new(primary);
    let check_primary = Arc::clone(&primary);
    let check_system = Arc::clone(&system_preferences);
    session.set_permission_check_handler(Box::new(move |event| {
        if event.permission != "media" {
            return true;
        }
        let primary_contents = check_primary();
        check_microphone_permission(&MediaPermissionCheck {
            contents_is_primary: event.contents_id.is_some()
                && event.contents_id == primary_contents,
            has_contents: event.contents_id.is_some(),
            is_main_frame: event.is_main_frame,
            origin: event.origin.clone(),
            media_type: event.media_type.clone(),
            os,
            macos_access: check_system.microphone_access_status(),
        })
    }));
    let request_primary = Arc::clone(&primary);
    session.set_permission_request_handler(Box::new(move |event, callback| {
        if event.permission != "media" {
            callback(true);
            return;
        }
        let media_types = event.media_types.clone().unwrap_or_default();
        let present_media_types = event.media_types.is_some();
        let decision = decide_microphone_permission(&MediaPermissionRequest {
            contents_is_primary: Some(event.contents_id) == request_primary(),
            is_main_frame: event.is_main_frame,
            requesting_url: event.requesting_url.clone(),
            media_types: if present_media_types {
                media_types
            } else {
                Vec::new()
            },
            os,
        });
        match decision {
            MediaPermissionDecision::Allow => callback(true),
            MediaPermissionDecision::Deny => callback(false),
            MediaPermissionDecision::AskOperatingSystem => {
                let ask = system_preferences.ask_microphone_access();
                dsh_prelude::tokio::spawn(async move {
                    callback(ask.await.unwrap_or(false));
                });
            }
        }
    }));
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

/// Native result of the platform open-directory panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeOpenDirectoryResult {
    pub canceled: bool,
    pub file_paths: Vec<String>,
}

/// Platform dialog seam. Implementations must open a directory chooser with exactly the
/// oracle options `openDirectory` and `createDirectory` parented to the supplied window.
#[dsh_prelude::async_trait]
pub trait NativeOpenDirectoryDialog: Send + Sync {
    async fn show_open_directory(
        &self,
        window_id: u64,
    ) -> std::result::Result<NativeOpenDirectoryResult, String>;
}

/// Native main-window operations needed by the picker.
pub trait DirectoryPickerWindow: Send + Sync {
    fn window_id(&self) -> u64;
    fn is_destroyed(&self) -> bool;
    fn is_minimized(&self) -> bool;
    fn restore(&self);
    fn show(&self);
    fn focus(&self);
}

/// IPC caller identity supplied by the native windowing bridge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryPickerEvent {
    pub sender_window_id: u64,
    pub sender_main_frame_window_id: u64,
    pub sender_frame_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DirectoryPickerFailure(String);

type DirectoryPickerOutcome = std::result::Result<Option<String>, DirectoryPickerFailure>;
type DirectoryPickerReceiver =
    dsh_prelude::tokio::sync::watch::Receiver<Option<DirectoryPickerOutcome>>;

/// Application-lifetime directory picker handler. It validates the owned main-frame
/// sender, foregrounds the current window in oracle order, shares one unanswered dialog
/// per window, and always releases the pending entry after success, cancellation, or failure.
pub struct DesktopDirectoryPicker {
    get_window: Box<dyn Fn() -> Option<Arc<dyn DirectoryPickerWindow>> + Send + Sync>,
    dialog: Arc<dyn NativeOpenDirectoryDialog>,
    pending: Arc<Mutex<HashMap<u64, DirectoryPickerReceiver>>>,
}

impl DesktopDirectoryPicker {
    pub fn new(
        get_window: impl Fn() -> Option<Arc<dyn DirectoryPickerWindow>> + Send + Sync + 'static,
        dialog: Arc<dyn NativeOpenDirectoryDialog>,
    ) -> Self {
        Self {
            get_window: Box::new(get_window),
            dialog,
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn join(
        mut receiver: DirectoryPickerReceiver,
    ) -> std::result::Result<Option<String>, DirectoryPickerFailure> {
        loop {
            if let Some(outcome) = receiver.borrow().clone() {
                return outcome;
            }
            if receiver.changed().await.is_err() {
                return Err(DirectoryPickerFailure(
                    "dsh desktop: directory picker operation ended without a result".into(),
                ));
            }
        }
    }

    /// Handle one directory-pick request.
    pub async fn pick(
        &self,
        event: &DirectoryPickerEvent,
    ) -> dsh_prelude::anyhow::Result<Option<String>> {
        use dsh_prelude::anyhow::{anyhow, bail};
        let Some(window) = (self.get_window)() else {
            bail!("dsh desktop: rejected directory picker from an unowned renderer")
        };
        if window.is_destroyed()
            || event.sender_window_id != window.window_id()
            || event.sender_main_frame_window_id != window.window_id()
        {
            bail!("dsh desktop: rejected directory picker from an unowned renderer")
        }
        match Url::parse(&event.sender_frame_url) {
            Ok(url) if url.scheme() == "dsh-app" && url.host_str() == Some("app") => {}
            _ => bail!("dsh desktop: rejected IPC from an unowned renderer"),
        }
        let window_id = window.window_id();
        let existing = {
            self.pending
                .lock()
                .expect("directory picker poisoned")
                .get(&window_id)
                .cloned()
        };
        if let Some(existing) = existing {
            return Self::join(existing).await.map_err(|error| anyhow!(error.0));
        }
        if window.is_minimized() {
            window.restore();
        }
        window.show();
        window.focus();

        let (complete, receiver) = dsh_prelude::tokio::sync::watch::channel(None);
        self.pending
            .lock()
            .expect("directory picker poisoned")
            .insert(window_id, receiver.clone());
        let dialog = Arc::clone(&self.dialog);
        let operation_window = Arc::clone(&window);
        let pending = Arc::clone(&self.pending);
        // Browser promises settle independently of whether their first caller remains
        // awaited. The spawned operation owns completion and cleanup for every joined caller.
        dsh_prelude::tokio::spawn(async move {
            let outcome = match dialog.show_open_directory(window_id).await {
                Ok(result) => Ok(directory_picker_result(
                    operation_window.is_destroyed(),
                    result.canceled,
                    result.file_paths.first().cloned(),
                )),
                Err(error) => Err(DirectoryPickerFailure(error)),
            };
            let _ = complete.send(Some(outcome));
            pending
                .lock()
                .expect("directory picker poisoned")
                .remove(&window_id);
        });
        Self::join(receiver).await.map_err(|error| anyhow!(error.0))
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

    struct TestPermissionSession {
        check: Option<MediaPermissionCheckHandler>,
        request: Option<MediaPermissionRequestHandler>,
    }

    impl TestPermissionSession {
        fn new() -> Self {
            Self {
                check: None,
                request: None,
            }
        }
    }

    impl MicrophonePermissionSession for TestPermissionSession {
        fn set_permission_check_handler(&mut self, handler: MediaPermissionCheckHandler) {
            self.check = Some(handler);
        }

        fn set_permission_request_handler(&mut self, handler: MediaPermissionRequestHandler) {
            self.request = Some(handler);
        }
    }

    struct TestSystemPreferences {
        status: MediaAccessStatus,
        answer: bool,
    }

    impl MicrophoneSystemPreferences for TestSystemPreferences {
        fn microphone_access_status(&self) -> MediaAccessStatus {
            self.status
        }

        fn ask_microphone_access(
            &self,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = std::result::Result<bool, ()>> + Send>,
        > {
            let answer = self.answer;
            Box::pin(async move { Ok(answer) })
        }
    }

    #[test]
    fn microphone_installation_preserves_check_and_request_policy() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut session = TestPermissionSession::new();
            install_microphone_permissions(
                &mut session,
                || Some(7),
                DesktopOperatingSystem::MacOs,
                Arc::new(TestSystemPreferences {
                    status: MediaAccessStatus::NotDetermined,
                    answer: true,
                }),
            );
            let check = session.check.as_ref().unwrap();
            assert!(check(&MediaPermissionCheckEvent {
                permission: "fullscreen".into(),
                contents_id: None,
                origin: "https://evil".into(),
                is_main_frame: false,
                media_type: None,
            }));
            assert!(!check(&MediaPermissionCheckEvent {
                permission: "media".into(),
                contents_id: Some(7),
                origin: "dsh-app://app/index.html".into(),
                is_main_frame: true,
                media_type: Some("audio".into()),
            }));
            let request = session.request.as_ref().unwrap();
            let (send, receive) = dsh_prelude::tokio::sync::oneshot::channel();
            request(
                MediaPermissionRequestEvent {
                    permission: "media".into(),
                    contents_id: 7,
                    requesting_url: "dsh-app://app/index.html".into(),
                    is_main_frame: true,
                    media_types: Some(vec!["audio".into()]),
                },
                Box::new(move |allowed| send.send(allowed).unwrap()),
            );
            assert!(receive.await.unwrap());
            let (send, receive) = dsh_prelude::tokio::sync::oneshot::channel();
            request(
                MediaPermissionRequestEvent {
                    permission: "media".into(),
                    contents_id: 7,
                    requesting_url: "dsh-app://app/index.html".into(),
                    is_main_frame: true,
                    media_types: None,
                },
                Box::new(move |allowed| send.send(allowed).unwrap()),
            );
            assert!(!receive.await.unwrap());
        });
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
    struct TestWindow {
        minimized: Mutex<bool>,
        actions: Mutex<Vec<&'static str>>,
    }

    impl DirectoryPickerWindow for TestWindow {
        fn window_id(&self) -> u64 {
            7
        }

        fn is_destroyed(&self) -> bool {
            false
        }

        fn is_minimized(&self) -> bool {
            *self.minimized.lock().unwrap()
        }

        fn restore(&self) {
            self.actions.lock().unwrap().push("restore");
            *self.minimized.lock().unwrap() = false;
        }

        fn show(&self) {
            self.actions.lock().unwrap().push("show");
        }

        fn focus(&self) {
            self.actions.lock().unwrap().push("focus");
        }
    }

    struct TestDialog {
        calls: Mutex<u64>,
    }

    #[dsh_prelude::async_trait]
    impl NativeOpenDirectoryDialog for TestDialog {
        async fn show_open_directory(
            &self,
            _window_id: u64,
        ) -> std::result::Result<NativeOpenDirectoryResult, String> {
            *self.calls.lock().unwrap() += 1;
            Ok(NativeOpenDirectoryResult {
                canceled: false,
                file_paths: vec!["/workspace".into()],
            })
        }
    }

    #[test]
    fn picker_foregrounds_once_and_shares_one_unanswered_dialog() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let window = Arc::new(TestWindow {
                minimized: Mutex::new(true),
                actions: Mutex::new(Vec::new()),
            });
            let dialog = Arc::new(TestDialog {
                calls: Mutex::new(0),
            });
            let picker_window = Arc::clone(&window);
            let picker =
                DesktopDirectoryPicker::new(move || Some(picker_window.clone()), dialog.clone());
            let event = DirectoryPickerEvent {
                sender_window_id: 7,
                sender_main_frame_window_id: 7,
                sender_frame_url: "dsh-app://app/".into(),
            };
            let first = picker.pick(&event);
            let second = picker.pick(&event);
            let (first, second) = dsh_prelude::futures::join!(first, second);
            assert_eq!(first.unwrap().as_deref(), Some("/workspace"));
            assert_eq!(second.unwrap().as_deref(), Some("/workspace"));
            assert_eq!(*dialog.calls.lock().unwrap(), 1);
            assert_eq!(
                window.actions.lock().unwrap().as_slice(),
                ["restore", "show", "focus"]
            );
        });
    }
}
