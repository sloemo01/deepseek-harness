//! Channel-specific default and failure policy over the shared shell settings document.

use std::fs;
use std::path::PathBuf;

use dsh_prelude::chrono::Utc;
use dsh_prelude::serde_json::json;

use super::settings_file::DesktopSettingsFile;
use super::types::{
    DesktopSettingsField, DesktopSettingsFileError, DesktopSettingsProblem,
    DesktopSettingsWriteEffect, DesktopUpdateChannel,
};

/// Startup channel or an error requiring suspension.
#[derive(Debug)]
pub enum DesktopUpdateSettingsResult {
    Ready {
        channel: DesktopUpdateChannel,
    },
    Error {
        error: Box<DesktopSettingsFileError>,
    },
}

/// No file watching; loading and explicit UI saves share shell storage and validation.
pub struct DesktopUpdateSettings {
    file: DesktopSettingsFile,
    pub path: PathBuf,
    packaged_channel: DesktopUpdateChannel,
}

impl DesktopUpdateSettings {
    pub fn new(user_data: impl Into<PathBuf>, packaged_channel: DesktopUpdateChannel) -> Self {
        let file = DesktopSettingsFile::new(&user_data.into());
        let path = file.path.clone();
        Self {
            file,
            path,
            packaged_channel,
        }
    }

    /// Startup channel or an error requiring suspension; never creates a missing file.
    pub fn load(&self) -> DesktopUpdateSettingsResult {
        match self.file.read() {
            super::types::DesktopSettingsRead::Error(error) => {
                DesktopUpdateSettingsResult::Error { error }
            }
            super::types::DesktopSettingsRead::Missing => DesktopUpdateSettingsResult::Ready {
                channel: self.packaged_channel,
            },
            super::types::DesktopSettingsRead::Ready { channel, .. } => match channel {
                DesktopSettingsField::Invalid(error) => {
                    DesktopUpdateSettingsResult::Error { error }
                }
                DesktopSettingsField::Valid(channel) => {
                    DesktopUpdateSettingsResult::Ready { channel }
                }
                DesktopSettingsField::Absent => DesktopUpdateSettingsResult::Ready {
                    channel: self.packaged_channel,
                },
            },
        }
    }

    /// Save a selection while preserving other fields. Confirmed writes with lock-release
    /// failures are tolerated after appending credential-free diagnostics to `.save.jsonl`.
    pub fn save(&self, channel: DesktopUpdateChannel) -> Result<(), DesktopSettingsFileError> {
        match self.file.save_channel(channel) {
            Ok(()) => Ok(()),
            Err(error) => {
                let written = matches!(
                    error.problem,
                    DesktopSettingsProblem::Write {
                        effect: DesktopSettingsWriteEffect::Written,
                        ..
                    }
                );
                if matches!(error.problem, DesktopSettingsProblem::Write { .. }) {
                    let reason = error
                        .cause
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "unknown".into());
                    let effect = match &error.problem {
                        DesktopSettingsProblem::Write { effect, .. } => match effect {
                            DesktopSettingsWriteEffect::Unchanged => "unchanged",
                            DesktopSettingsWriteEffect::Unknown => "unknown",
                            DesktopSettingsWriteEffect::Written => "written",
                        },
                        _ => unreachable!(),
                    };
                    let entry = json!({
                        "time": Utc::now().to_rfc3339(),
                        "event": "settings-save-failed",
                        "effect": effect,
                        "path": self.path,
                        "reason": reason,
                    });
                    if let Err(log_error) = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(format!("{}.save.jsonl", self.path.display()))
                        .and_then(|mut file| {
                            use std::io::Write;
                            writeln!(file, "{entry}").and_then(|()| file.sync_data())
                        })
                    {
                        eprintln!(
                            "desktop settings: could not persist save warning {entry}: {log_error}"
                        );
                    }
                }
                if written { Ok(()) } else { Err(error) }
            }
        }
    }
}
