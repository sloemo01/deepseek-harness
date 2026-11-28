//! Update-preparation error classification and channel policy.

use std::{error::Error, fmt};

use dsh_prelude::serde::{Deserialize, Serialize};

/// Stable preparation cause shared by native presentations.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum DesktopUpdatePreparationFailureKind {
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

/// Localized update preparation failure with separately displayed diagnostics.
#[derive(Debug)]
pub struct DesktopUpdatePreparationError {
    pub kind: DesktopUpdatePreparationFailureKind,
    message: String,
    pub technical_details: Option<String>,
}

impl DesktopUpdatePreparationError {
    pub fn new(
        kind: DesktopUpdatePreparationFailureKind,
        message: impl Into<String>,
        technical_details: Option<String>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            technical_details,
        }
    }
}

impl fmt::Display for DesktopUpdatePreparationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for DesktopUpdatePreparationError {}

/// Current filesystem failure, independent of previous cache cleanup attempts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DownloadFailureKind {
    Space,
    Permission,
    Busy,
}

/// Error facts supplied by the failing filesystem operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DownloadErrorFacts {
    pub code: Option<String>,
    pub message: String,
    pub path: Option<String>,
    pub destination: Option<String>,
}

/// Structured download diagnostics. Field names retain the camelCase wire shape.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DownloadFailureDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_failure: Option<DownloadFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub technical_details: Option<String>,
}

/// Preserve current download diagnostics; never infer a cause from older cleanup.
pub fn download_failure_details(error: &DownloadErrorFacts) -> DownloadFailureDetails {
    let Some(code) = error.code.as_deref() else {
        return DownloadFailureDetails::default();
    };
    let download_failure = match code {
        "ENOSPC" => Some(DownloadFailureKind::Space),
        "EACCES" | "EPERM" | "EROFS" => Some(DownloadFailureKind::Permission),
        "EBUSY" => Some(DownloadFailureKind::Busy),
        _ => None,
    };
    let technical_details = [
        Some(code.to_owned()),
        Some(error.message.clone()),
        error.path.clone(),
        error.destination.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    DownloadFailureDetails {
        download_failure,
        technical_details: Some(technical_details),
    }
}

/// Native representation of the updater settings controlled by channel selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UpdaterChannelSettings {
    pub channel: &'static str,
    pub allow_downgrade: bool,
    pub allow_prerelease: bool,
}

/// Select the operator-managed feed, accepting prereleases while preventing downgrades.
pub fn select_update_channel_settings(
    channel: super::environment::DesktopUpdateChannel,
) -> UpdaterChannelSettings {
    UpdaterChannelSettings {
        channel: channel.as_str(),
        // The oracle library's channel setter enables downgrades; the Desktop shell resets it.
        allow_downgrade: false,
        allow_prerelease: true,
    }
}

/// Apply channel policy to any native updater facade exposing the three equivalent fields.
pub fn select_update_channel(
    updater: &mut UpdaterChannelSettings,
    channel: super::environment::DesktopUpdateChannel,
) {
    *updater = select_update_channel_settings(channel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u018a::environment::DesktopUpdateChannel;

    #[test]
    fn filesystem_codes_map_to_download_causes() {
        let details = download_failure_details(&DownloadErrorFacts {
            code: Some("ENOSPC".into()),
            message: "no space".into(),
            path: Some("/tmp/update".into()),
            destination: None,
        });
        assert_eq!(details.download_failure, Some(DownloadFailureKind::Space));
        assert_eq!(
            details.technical_details.as_deref(),
            Some("ENOSPC\nno space\n/tmp/update")
        );
    }

    #[test]
    fn updater_channel_prevents_downgrades() {
        let mut updater = UpdaterChannelSettings {
            channel: "nightly",
            allow_downgrade: true,
            allow_prerelease: false,
        };
        select_update_channel(&mut updater, DesktopUpdateChannel::Stable);
        assert_eq!(updater.channel, "stable");
        assert!(!updater.allow_downgrade);
        assert!(updater.allow_prerelease);
    }
}
