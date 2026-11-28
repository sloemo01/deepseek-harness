//! Shared desktop shell types used by this unit.
//!
//! Several of these types are narrow local facades for seams owned by other
//! migration units (`locale`, `settings-file`, account, analytics, and native
//! windowing). They intentionally expose only the behavior consumed by the
//! files assigned to this unit; integration replaces them with cross-unit
//! imports once those owners land.

use std::fmt;
use std::path::PathBuf;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Desktop shell language identifier.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum DesktopLocaleId {
    #[serde(rename = "en_US")]
    EnUs,
    #[serde(rename = "zh_CN")]
    ZhCn,
}

impl DesktopLocaleId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EnUs => "en_US",
            Self::ZhCn => "zh_CN",
        }
    }
}

impl fmt::Display for DesktopLocaleId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Resolve a system or cached language exactly like the shell locale owner:
/// Chinese localizations select `zh_CN`; every other value falls back to `en_US`.
pub fn resolve_desktop_locale_id(value: &str) -> DesktopLocaleId {
    if value.to_ascii_lowercase().starts_with("zh") {
        DesktopLocaleId::ZhCn
    } else {
        DesktopLocaleId::EnUs
    }
}

/// Localized shell copy consumed by this unit. The full desktop locale owner
/// has a much larger table; these are exactly the keys read by the oracle files
/// in this unit, kept as a facade rather than duplicated as English literals.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, crate = "dsh_prelude::serde")]
pub struct DesktopMessages {
    pub about_product: String,
    pub background_notice_body: String,
    pub background_notice_confirm: String,
    pub open_application: String,
    pub quit_application: String,
    pub mandatory_ready: String,
    pub mandatory_notification: String,
    pub update_configuration_failed: String,
    pub update_check_failed: String,
    pub update_check_network_failed: String,
    pub update_download_failed: String,
    pub update_download_space_failed: String,
    pub update_download_permission_failed: String,
    pub update_download_busy_failed: String,
    pub update_download_network_failed: String,
    pub update_install_failed: String,
    pub update_install_network_failed: String,
    pub update_stop_failed: String,
    pub update_tasks_changed: String,
    pub update_tasks_unavailable: String,
    pub update_fullscreen_timeout: String,
    pub update_configuration_read: String,
    pub update_configuration_format: String,
    pub update_configuration_channel: String,
    pub update_configuration_cleanup: String,
}

/// Narrow locale facade.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, crate = "dsh_prelude::serde")]
pub struct DesktopLocale {
    pub id: DesktopLocaleId,
    pub messages: DesktopMessages,
}

impl Default for DesktopLocaleId {
    fn default() -> Self {
        Self::EnUs
    }
}

/// Update channel values accepted by the shared shell settings document.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

impl DesktopUpdateChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "nightly" => Some(Self::Nightly),
            "stable" => Some(Self::Stable),
            _ => None,
        }
    }
}

/// Failure phases of the desktop updater.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateOperation {
    Check,
    Download,
    Install,
    Configuration,
}

impl DesktopUpdateOperation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Download => "download",
            Self::Install => "install",
            Self::Configuration => "configuration",
        }
    }
}

/// Preparation failure kinds safe for renderer consumption.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum DesktopUpdatePreparationFailureKind {
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

/// Download filesystem failure kinds safe for renderer consumption.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateDownloadFailure {
    Space,
    Permission,
    Busy,
}

/// Phases of the desktop updater.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    Installing,
    Ready,
    Error,
}

/// Main-owned update state. Field names retain the camelCase wire representation.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default, crate = "dsh_prelude::serde")]
pub struct DesktopUpdateState {
    pub phase: DesktopUpdatePhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub technical_details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_operation: Option<DesktopUpdateOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preparation_failure: Option<DesktopUpdatePreparationFailureKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_failure: Option<DesktopUpdateDownloadFailure>,
}

impl Default for DesktopUpdatePhase {
    fn default() -> Self {
        Self::Idle
    }
}

/// Stable classified updater failure kind.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateFailureKind {
    Configuration,
    Check,
    CheckNetwork,
    Download,
    DownloadNetwork,
    DownloadSpace,
    DownloadPermission,
    DownloadBusy,
    Install,
    InstallNetwork,
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

/// Semantic update status projected to product UI.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopUpdatePresentation {
    pub phase: DesktopUpdatePhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<DesktopUpdateFailureKind>,
}

/// Classification of shell settings-file failures. This is a local facade for
/// the settings-file unit; the discrimination and serialized facts are exact.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopSettingsProblem {
    Read,
    Invalid {
        reason: DesktopSettingsInvalidReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        field: Option<DesktopUpdatePreferenceField>,
    },
    Write {
        operation: DesktopSettingsWriteOperation,
        effect: DesktopSettingsWriteEffect,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopSettingsInvalidReason {
    Json,
    Structure,
    Field,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdatePreferenceField {
    AllowTestAuthPopupWindow,
    Channel,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopSettingsWriteOperation {
    Initialize,
    Save,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopSettingsWriteEffect {
    Unchanged,
    Unknown,
    Written,
}

/// Structured settings failure that never carries document contents.
#[derive(Debug)]
pub struct DesktopSettingsFileError {
    pub problem: DesktopSettingsProblem,
    pub path: PathBuf,
    pub cause: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl DesktopSettingsFileError {
    pub fn new(problem: DesktopSettingsProblem, path: impl Into<PathBuf>) -> Self {
        Self {
            problem,
            path: path.into(),
            cause: None,
        }
    }

    pub fn with_cause(
        problem: DesktopSettingsProblem,
        path: impl Into<PathBuf>,
        cause: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            problem,
            path: path.into(),
            cause: Some(Box::new(cause)),
        }
    }
}

impl fmt::Display for DesktopSettingsFileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match &self.problem {
            DesktopSettingsProblem::Read => "read",
            DesktopSettingsProblem::Invalid { .. } => "invalid",
            DesktopSettingsProblem::Write { .. } => "write",
        };
        write!(
            formatter,
            "desktop settings: {kind}: {}",
            self.path.display()
        )
    }
}

impl std::error::Error for DesktopSettingsFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn std::error::Error + 'static))
    }
}

/// Independent state of one typed update preference.
#[derive(Debug, Eq, PartialEq)]
pub enum DesktopSettingsField<T> {
    Absent,
    Valid(T),
    Invalid(Box<DesktopSettingsFileError>),
}

impl Eq for DesktopSettingsFileError {}
impl PartialEq for DesktopSettingsFileError {
    fn eq(&self, other: &Self) -> bool {
        self.problem == other.problem && self.path == other.path
    }
}

/// Read state of the shared desktop settings document.
#[derive(Debug, Eq, PartialEq)]
pub enum DesktopSettingsRead {
    Missing,
    Error(Box<DesktopSettingsFileError>),
    Ready {
        document: Value,
        allow_test_auth_popup_window: DesktopSettingsField<bool>,
        channel: DesktopSettingsField<DesktopUpdateChannel>,
    },
}

/// In-memory asynchronous settings-file facade. A full atomic locked backend is
/// owned by another migration unit; this trait is the narrow seam required by
/// update settings in this unit.
pub trait DesktopSettingsBackend: Send + Sync {
    fn read(&self) -> impl Future<Output = DesktopSettingsRead> + Send + '_;
    fn save_channel(
        &self,
        channel: DesktopUpdateChannel,
    ) -> impl Future<Output = Result<(), DesktopSettingsFileError>> + Send + '_;
}
