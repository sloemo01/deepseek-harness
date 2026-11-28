//! Served-page status banner copy model and native styling constants.
use super::viewer_status::ViewerStatus;
use crate::units::u049a::liveshare_t;
use dsh_ui_prelude::Locale;
pub const STATUS_ID: &str = "liveshare-viewer-status";
pub const STATUS_MESSAGE_ID: &str = "liveshare-viewer-status-message";
pub const STATUS_HINT_ID: &str = "liveshare-viewer-status-hint";
pub const BANNER_BORDER_WIDTH_PX: f32 = 0.5;
pub const BANNER_TOP_PX: f32 = 12.0;
pub const BANNER_RADIUS_PX: f32 = 10.0;
pub const BANNER_MAX_WIDTH_PX: f32 = 640.0;
pub const BANNER_FONT_SIZE_PX: f32 = 13.0;
pub const BANNER_HINT_FONT_SIZE_PX: f32 = 12.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerStatusAction {
    Reload,
    SignIn,
    Directory,
    Retry,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerStatusBannerAction {
    pub kind: ViewerStatusAction,
    pub label: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerStatusBannerModel {
    pub message: String,
    pub hint: Option<String>,
    pub actions: Vec<ViewerStatusBannerAction>,
}
fn step(
    status: ViewerStatus,
) -> Option<(
    &'static str,
    Option<&'static str>,
    &'static [(ViewerStatusAction, &'static str)],
)> {
    use ViewerStatusAction as A;
    match status {
        ViewerStatus::Ready => None,
        ViewerStatus::Invalid => Some((
            "viewer.status.invalid",
            Some("viewer.status.invalidHint"),
            &[(A::Directory, "viewer.action.directory")],
        )),
        ViewerStatus::Offline => Some((
            "viewer.status.offline",
            Some("viewer.status.offlineHint"),
            &[(A::Retry, "viewer.action.retry")],
        )),
        ViewerStatus::Stopped => Some((
            "viewer.status.stopped",
            Some("viewer.status.stoppedHint"),
            &[(A::Directory, "viewer.action.directory")],
        )),
        ViewerStatus::Expired => Some((
            "viewer.status.expired",
            Some("viewer.status.expiredHint"),
            &[(A::Directory, "viewer.action.directory")],
        )),
        ViewerStatus::Reauthenticate => Some((
            "viewer.status.reauthenticate",
            None,
            &[(A::SignIn, "viewer.action.signIn")],
        )),
        ViewerStatus::Unavailable => Some((
            "viewer.status.unavailable",
            Some("viewer.status.unavailableHint"),
            &[(A::Reload, "viewer.action.reload")],
        )),
        ViewerStatus::Connecting => Some(("viewer.status.connecting", None, &[])),
    }
}
/// Exact copy and action ordering of the served-page banner; `ready` is hidden.
pub fn viewer_status_banner_model(
    status: ViewerStatus,
    locale: Locale,
) -> Option<ViewerStatusBannerModel> {
    let (message, hint, actions) = step(status)?;
    Some(ViewerStatusBannerModel {
        message: liveshare_t(locale, message, &[]),
        hint: hint.map(|key| liveshare_t(locale, key, &[])),
        actions: actions
            .iter()
            .map(|(kind, label)| ViewerStatusBannerAction {
                kind: *kind,
                label: liveshare_t(locale, label, &[]),
            })
            .collect(),
    })
}
