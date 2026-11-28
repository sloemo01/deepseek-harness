//! Internal exact settings-file seam used by `update-settings`.
//!
//! The owning migration unit for `settings-file.ts` is outside this lane. This
//! implementation is intentionally private to `u012d` and covers the behavior
//! consumed here: independent field validation, missing-file defaults, unknown
//! field preservation, private modes, atomic replacement, and write-effect
//! classification. Integration can replace it with the cross-unit owner without
//! changing the public update-settings API.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::{Map, Value, json};

use super::types::{
    DesktopSettingsField, DesktopSettingsFileError, DesktopSettingsInvalidReason,
    DesktopSettingsProblem, DesktopSettingsRead, DesktopSettingsWriteEffect,
    DesktopSettingsWriteOperation, DesktopUpdateChannel, DesktopUpdatePreferenceField,
};

pub fn desktop_settings_path(user_data: &Path) -> PathBuf {
    user_data.join("desktop").join("settings.json")
}

pub struct DesktopSettingsFile {
    pub path: PathBuf,
}

impl DesktopSettingsFile {
    pub fn new(user_data: &Path) -> Self {
        Self {
            path: desktop_settings_path(user_data),
        }
    }

    pub fn read(&self) -> DesktopSettingsRead {
        let raw = match fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return DesktopSettingsRead::Missing;
            }
            Err(error) => {
                return DesktopSettingsRead::Error(Box::new(DesktopSettingsFileError::with_cause(
                    DesktopSettingsProblem::Read,
                    self.path.clone(),
                    error,
                )));
            }
        };
        let value: Value = match dsh_prelude::serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(_) => {
                return DesktopSettingsRead::Error(Box::new(DesktopSettingsFileError::new(
                    DesktopSettingsProblem::Invalid {
                        reason: DesktopSettingsInvalidReason::Json,
                        field: None,
                    },
                    self.path.clone(),
                )));
            }
        };
        self.inspect(value)
    }

    fn inspect(&self, value: Value) -> DesktopSettingsRead {
        if !value.is_object() {
            return DesktopSettingsRead::Error(Box::new(DesktopSettingsFileError::new(
                DesktopSettingsProblem::Invalid {
                    reason: DesktopSettingsInvalidReason::Structure,
                    field: None,
                },
                self.path.clone(),
            )));
        }
        let updates = value
            .get("updates")
            .filter(|value| !value.is_null())
            .cloned();
        if updates.as_ref().is_some_and(|value| !value.is_object()) {
            return DesktopSettingsRead::Error(Box::new(DesktopSettingsFileError::new(
                DesktopSettingsProblem::Invalid {
                    reason: DesktopSettingsInvalidReason::Structure,
                    field: None,
                },
                self.path.clone(),
            )));
        }
        let updates = updates.unwrap_or_else(|| json!({}));
        let invalid = |field| {
            DesktopSettingsFileError::new(
                DesktopSettingsProblem::Invalid {
                    reason: DesktopSettingsInvalidReason::Field,
                    field: Some(field),
                },
                self.path.clone(),
            )
        };
        let allow_test_auth_popup_window = match updates.get("allowTestAuthPopupWindow") {
            None | Some(Value::Null) => DesktopSettingsField::Absent,
            Some(Value::Bool(value)) => DesktopSettingsField::Valid(*value),
            Some(_) => DesktopSettingsField::Invalid(Box::new(invalid(
                DesktopUpdatePreferenceField::AllowTestAuthPopupWindow,
            ))),
        };
        let channel = match updates.get("channel").and_then(Value::as_str) {
            None if updates.get("channel").is_none_or(Value::is_null) => {
                DesktopSettingsField::Absent
            }
            Some(value) => match DesktopUpdateChannel::parse(value) {
                Some(channel) => DesktopSettingsField::Valid(channel),
                None => DesktopSettingsField::Invalid(Box::new(invalid(
                    DesktopUpdatePreferenceField::Channel,
                ))),
            },
            None => DesktopSettingsField::Invalid(Box::new(invalid(
                DesktopUpdatePreferenceField::Channel,
            ))),
        };
        DesktopSettingsRead::Ready {
            document: value,
            allow_test_auth_popup_window,
            channel,
        }
    }

    pub fn save_channel(
        &self,
        channel: DesktopUpdateChannel,
    ) -> Result<(), DesktopSettingsFileError> {
        let mut effect = DesktopSettingsWriteEffect::Unchanged;
        let write_error = |error: io::Error, effect| {
            DesktopSettingsFileError::with_cause(
                DesktopSettingsProblem::Write {
                    operation: DesktopSettingsWriteOperation::Save,
                    effect,
                },
                self.path.clone(),
                error,
            )
        };
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| write_error(error, effect))?;
        }
        let current = self.read();
        if let DesktopSettingsRead::Error(error) = current {
            return Err(*error);
        }
        let mut document = match current {
            DesktopSettingsRead::Ready { document, .. } => {
                document.as_object().cloned().unwrap_or_default()
            }
            DesktopSettingsRead::Missing => Map::new(),
            DesktopSettingsRead::Error(_) => unreachable!(),
        };
        let mut updates = document
            .get("updates")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        updates.insert("channel".into(), json!(channel));
        document.insert("updates".into(), Value::Object(updates));
        let raw = format!(
            "{}\n",
            dsh_prelude::serde_json::to_string_pretty(&Value::Object(document)).unwrap_or_default()
        );
        effect = DesktopSettingsWriteEffect::Unknown;
        let temporary = self
            .path
            .with_extension(format!("json.tmp-{}", std::process::id()));
        fs::write(&temporary, raw.as_bytes()).map_err(|error| write_error(error, effect))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&temporary, &self.path).map_err(|error| write_error(error, effect))?;
        effect = DesktopSettingsWriteEffect::Written;
        let _ = effect;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_fields_are_independent_and_unknown_fields_survive() {
        let root = std::env::temp_dir().join(format!("dsh-settings-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let file = DesktopSettingsFile::new(&root);
        fs::create_dir_all(file.path.parent().unwrap()).unwrap();
        fs::write(
            &file.path,
            r#"{"other":1,"updates":{"channel":"bad","future":2}}"#,
        )
        .unwrap();
        let DesktopSettingsRead::Ready { channel, .. } = file.read() else {
            panic!("ready")
        };
        assert!(matches!(channel, DesktopSettingsField::Invalid(_)));
        file.save_channel(DesktopUpdateChannel::Stable).unwrap();
        let saved: Value =
            dsh_prelude::serde_json::from_str(&fs::read_to_string(file.path).unwrap()).unwrap();
        assert_eq!(saved["other"], 1);
        assert_eq!(saved["updates"]["future"], 2);
        assert_eq!(saved["updates"]["channel"], "stable");
        let _ = fs::remove_dir_all(&root);
    }
}
