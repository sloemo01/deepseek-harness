//! Safe user-facing classifications for shell update settings failures.

use super::types::{
    DesktopMessages, DesktopSettingsFileError, DesktopSettingsProblem, DesktopSettingsWriteEffect,
    DesktopUpdatePreferenceField,
};

/// Persistent reason updates are suspended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopConfigurationFailure {
    Read,
    Format,
    Channel,
    Cleanup,
}

/// Short trustworthy toast reason for a failed channel change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopChannelSaveFailure {
    Apply,
    Uncertain,
    Format,
    Permission,
    Save,
}

/// Classify an unreadable startup selection without exposing file contents.
pub fn configuration_failure(error: &DesktopSettingsFileError) -> DesktopConfigurationFailure {
    match &error.problem {
        DesktopSettingsProblem::Invalid {
            reason: super::types::DesktopSettingsInvalidReason::Field,
            field: Some(DesktopUpdatePreferenceField::Channel),
        } => DesktopConfigurationFailure::Channel,
        DesktopSettingsProblem::Invalid { .. } => DesktopConfigurationFailure::Format,
        _ => DesktopConfigurationFailure::Read,
    }
}

/// Reduce an operation failure to a short, trustworthy toast reason.
pub fn channel_save_failure(
    error: &(dyn std::error::Error + 'static),
) -> DesktopChannelSaveFailure {
    let Some(error) = error.downcast_ref::<DesktopSettingsFileError>() else {
        return DesktopChannelSaveFailure::Apply;
    };
    match &error.problem {
        DesktopSettingsProblem::Write {
            effect: DesktopSettingsWriteEffect::Unknown,
            ..
        } => DesktopChannelSaveFailure::Uncertain,
        DesktopSettingsProblem::Invalid { .. } => DesktopChannelSaveFailure::Format,
        _ => {
            if error
                .cause
                .as_ref()
                .and_then(|cause| cause.downcast_ref::<std::io::Error>())
                .is_some_and(|cause| {
                    matches!(cause.kind(), std::io::ErrorKind::PermissionDenied)
                        || cause.raw_os_error() == Some(1)
                })
            {
                DesktopChannelSaveFailure::Permission
            } else {
                DesktopChannelSaveFailure::Save
            }
        }
    }
}

/// Explain an actual suspension and its recovery action.
pub fn configuration_message<'a>(
    reason: DesktopConfigurationFailure,
    messages: &'a DesktopMessages,
) -> &'a str {
    match reason {
        DesktopConfigurationFailure::Read => &messages.update_configuration_read,
        DesktopConfigurationFailure::Format => &messages.update_configuration_format,
        DesktopConfigurationFailure::Channel => &messages.update_configuration_channel,
        DesktopConfigurationFailure::Cleanup => &messages.update_configuration_cleanup,
    }
}
