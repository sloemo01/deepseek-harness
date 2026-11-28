//! Shared shell settings storage; reads have no side effects and fields fail independently.

use std::path::{Path, PathBuf};

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::{Map, Value, json},
    tokio,
};
use dsh_util_atomic_write::{
    FileLockOptions, WithFileLockError, WriteFileAtomicOptions, with_file_lock, write_file_atomic,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopUpdatePreferences {
    pub allow_test_auth_popup_window: bool,
    pub channel: DesktopUpdateChannel,
}

/// Unknown root and update fields survive read-modify-write operations.
pub type DesktopSettingsDocument = Map<String, Value>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DesktopSettingsProblem {
    Read,
    InvalidJson,
    InvalidStructure,
    InvalidField(&'static str),
    Write {
        operation: &'static str,
        effect: &'static str,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopSettingsFileError {
    pub problem: DesktopSettingsProblem,
    pub path: PathBuf,
    pub cause: Option<String>,
}

impl DesktopSettingsFileError {
    fn new(problem: DesktopSettingsProblem, path: &Path, cause: Option<String>) -> Self {
        Self {
            problem,
            path: path.to_path_buf(),
            cause,
        }
    }
}

impl std::fmt::Display for DesktopSettingsFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.problem {
            DesktopSettingsProblem::Read => "read",
            DesktopSettingsProblem::InvalidJson
            | DesktopSettingsProblem::InvalidStructure
            | DesktopSettingsProblem::InvalidField(_) => "invalid",
            DesktopSettingsProblem::Write { .. } => "write",
        };
        write!(f, "desktop settings: {kind}: {}", self.path.display())
    }
}

impl std::error::Error for DesktopSettingsFileError {}

#[derive(Clone, Debug, PartialEq)]
pub enum DesktopSettingsField<T> {
    Absent,
    Valid(T),
    Invalid(DesktopSettingsFileError),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesktopUpdatePreferenceFields {
    pub allow_test_auth_popup_window: DesktopSettingsField<bool>,
    pub channel: DesktopSettingsField<DesktopUpdateChannel>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DesktopSettingsRead {
    Missing,
    Error(DesktopSettingsFileError),
    Ready {
        document: DesktopSettingsDocument,
        fields: Box<DesktopUpdatePreferenceFields>,
    },
}

impl DesktopSettingsRead {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }
}

fn boolean_field(
    value: Option<&Value>,
    name: &'static str,
    path: &Path,
) -> DesktopSettingsField<bool> {
    match value {
        None => DesktopSettingsField::Absent,
        Some(Value::Bool(value)) => DesktopSettingsField::Valid(*value),
        Some(_) => DesktopSettingsField::Invalid(DesktopSettingsFileError::new(
            DesktopSettingsProblem::InvalidField(name),
            path,
            None,
        )),
    }
}

pub fn is_desktop_update_channel(value: &Value) -> bool {
    matches!(value.as_str(), Some("nightly" | "stable"))
}

fn channel_field(value: Option<&Value>, path: &Path) -> DesktopSettingsField<DesktopUpdateChannel> {
    match value {
        None => DesktopSettingsField::Absent,
        Some(Value::String(value)) if value == "nightly" => {
            DesktopSettingsField::Valid(DesktopUpdateChannel::Nightly)
        }
        Some(Value::String(value)) if value == "stable" => {
            DesktopSettingsField::Valid(DesktopUpdateChannel::Stable)
        }
        Some(_) => DesktopSettingsField::Invalid(DesktopSettingsFileError::new(
            DesktopSettingsProblem::InvalidField("channel"),
            path,
            None,
        )),
    }
}

pub fn desktop_settings_path(user_data: impl AsRef<Path>) -> PathBuf {
    user_data.as_ref().join("desktop").join("settings.json")
}

/// File operations do not watch, cache, choose defaults, or apply runtime preferences.
pub struct DesktopSettingsFile {
    pub path: PathBuf,
}

impl DesktopSettingsFile {
    pub fn new(user_data: impl AsRef<Path>) -> Self {
        Self {
            path: desktop_settings_path(user_data),
        }
    }

    /// Fresh file and field states; performs no creation or repair.
    pub async fn read(&self) -> DesktopSettingsRead {
        let raw = match tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return DesktopSettingsRead::Missing;
            }
            Err(error) => {
                return DesktopSettingsRead::Error(DesktopSettingsFileError::new(
                    DesktopSettingsProblem::Read,
                    &self.path,
                    Some(error.to_string()),
                ));
            }
        };
        let value = match dsh_prelude::serde_json::from_str::<Value>(&raw) {
            Ok(value) => value,
            Err(_) => {
                return DesktopSettingsRead::Error(DesktopSettingsFileError::new(
                    DesktopSettingsProblem::InvalidJson,
                    &self.path,
                    None,
                ));
            }
        };
        self.inspect(value)
    }

    fn inspect(&self, value: Value) -> DesktopSettingsRead {
        let Value::Object(document) = value else {
            return DesktopSettingsRead::Error(DesktopSettingsFileError::new(
                DesktopSettingsProblem::InvalidStructure,
                &self.path,
                None,
            ));
        };
        if let Some(updates) = document.get("updates") {
            if !updates.is_object() {
                return DesktopSettingsRead::Error(DesktopSettingsFileError::new(
                    DesktopSettingsProblem::InvalidStructure,
                    &self.path,
                    None,
                ));
            }
        }
        let updates = document.get("updates").and_then(Value::as_object);
        DesktopSettingsRead::Ready {
            fields: Box::new(DesktopUpdatePreferenceFields {
                allow_test_auth_popup_window: boolean_field(
                    updates.and_then(|updates| updates.get("allowTestAuthPopupWindow")),
                    "allowTestAuthPopupWindow",
                    &self.path,
                ),
                channel: channel_field(
                    updates.and_then(|updates| updates.get("channel")),
                    &self.path,
                ),
            }),
            document,
        }
    }

    /// Explicit startup initialization; existing files, including invalid ones, are never replaced.
    pub async fn initialize(&self) -> DesktopSettingsRead {
        let current = self.read().await;
        if !matches!(current, DesktopSettingsRead::Missing) {
            return current;
        }
        match self.mutate(Mutation::Initialize).await {
            Ok(read) => read,
            Err(error) => DesktopSettingsRead::Error(error),
        }
    }

    /// Patch known fields under the shared writer lock, preserving unknown and unrelated invalid fields.
    pub async fn save_updates(
        &self,
        updates: PartialDesktopUpdatePreferences,
    ) -> Result<(), DesktopSettingsFileError> {
        let result = self.mutate(Mutation::Save(updates)).await?;
        if let DesktopSettingsRead::Error(error) = result {
            return Err(error);
        }
        Ok(())
    }

    async fn mutate(
        &self,
        request: Mutation,
    ) -> Result<DesktopSettingsRead, DesktopSettingsFileError> {
        let operation_name = request.operation_name();
        let mut effect = "unchanged";
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|error| {
                DesktopSettingsFileError::new(
                    DesktopSettingsProblem::Write {
                        operation: operation_name,
                        effect,
                    },
                    &self.path,
                    Some(error.to_string()),
                )
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = tokio::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                    .await;
            }
        }
        enum OperationFailure {
            Settings(DesktopSettingsFileError),
            Io(std::io::Error),
        }
        let path = self.path.clone();
        let result = with_file_lock(
            &self.path,
            || async {
                let current = self.read().await;
                if let DesktopSettingsRead::Error(error) = current {
                    return Err(OperationFailure::Settings(error));
                }
                if matches!(request, Mutation::Initialize)
                    && !matches!(current, DesktopSettingsRead::Missing)
                {
                    return Ok(current);
                }
                let mut document = match current {
                    DesktopSettingsRead::Ready { document, .. } => document,
                    DesktopSettingsRead::Missing => Map::new(),
                    DesktopSettingsRead::Error(_) => unreachable!(),
                };
                let mut updates_object = document
                    .get("updates")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                match &request {
                    Mutation::Initialize => {
                        updates_object.insert("allowTestAuthPopupWindow".to_string(), json!(false));
                    }
                    Mutation::Save(updates) => {
                        if let Some(value) = updates.allow_test_auth_popup_window {
                            updates_object
                                .insert("allowTestAuthPopupWindow".to_string(), json!(value));
                        }
                        if let Some(value) = updates.channel {
                            updates_object.insert(
                                "channel".to_string(),
                                json!(match value {
                                    DesktopUpdateChannel::Nightly => "nightly",
                                    DesktopUpdateChannel::Stable => "stable",
                                }),
                            );
                        }
                    }
                }
                document.insert("updates".to_string(), Value::Object(updates_object));
                let next = Value::Object(document);
                let raw = format!(
                    "{}\n",
                    dsh_prelude::serde_json::to_string_pretty(&next)
                        .unwrap_or_else(|_| "null".into())
                );
                effect = "unknown";
                match request {
                    Mutation::Initialize => {
                        let mut options = tokio::fs::OpenOptions::new();
                        options.write(true).create_new(true);
                        #[cfg(unix)]
                        {
                            options.mode(0o600);
                        }
                        match options.open(&path).await {
                            Ok(mut file) => {
                                use tokio::io::AsyncWriteExt;
                                if let Err(error) = file.write_all(raw.as_bytes()).await {
                                    return Err(OperationFailure::Io(error));
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                                effect = "unchanged";
                                return Ok(self.read().await);
                            }
                            Err(error) => return Err(OperationFailure::Io(error)),
                        }
                    }
                    Mutation::Save(_) => {
                        if let Err(error) = write_file_atomic(
                            &path,
                            raw.as_bytes(),
                            WriteFileAtomicOptions {
                                mode: 0o600,
                                dir_mode: Some(0o700),
                            },
                        )
                        .await
                        {
                            return Err(OperationFailure::Io(error));
                        }
                    }
                }
                effect = "written";
                Ok(self.inspect(next))
            },
            FileLockOptions::default(),
        )
        .await;
        match result {
            Ok(read) => Ok(read),
            Err(WithFileLockError::Operation(OperationFailure::Settings(error))) => Err(error),
            Err(WithFileLockError::Operation(OperationFailure::Io(error))) => {
                Err(DesktopSettingsFileError::new(
                    DesktopSettingsProblem::Write {
                        operation: operation_name,
                        effect,
                    },
                    &self.path,
                    Some(error.to_string()),
                ))
            }
            Err(WithFileLockError::Io(error)) => Err(DesktopSettingsFileError::new(
                DesktopSettingsProblem::Write {
                    operation: operation_name,
                    effect,
                },
                &self.path,
                Some(error.to_string()),
            )),
            Err(WithFileLockError::LockTimeout(error)) => Err(DesktopSettingsFileError::new(
                DesktopSettingsProblem::Write {
                    operation: operation_name,
                    effect,
                },
                &self.path,
                Some(error.to_string()),
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PartialDesktopUpdatePreferences {
    pub allow_test_auth_popup_window: Option<bool>,
    pub channel: Option<DesktopUpdateChannel>,
}

enum Mutation {
    Initialize,
    Save(PartialDesktopUpdatePreferences),
}

impl Mutation {
    fn operation_name(&self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::Save(_) => "save",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (PathBuf, DesktopSettingsFile) {
        let root = std::env::temp_dir().join(format!(
            "dsh-settings-test-{}-{}",
            std::process::id(),
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        (root.clone(), DesktopSettingsFile::new(root))
    }

    #[tokio::test]
    async fn missing_initialize_and_field_validation() {
        let (root, settings) = file();
        assert!(matches!(
            settings.read().await,
            DesktopSettingsRead::Missing
        ));
        let initialized = settings.initialize().await;
        let DesktopSettingsRead::Ready { fields, .. } = initialized else {
            panic!("expected ready")
        };
        assert!(matches!(
            fields.allow_test_auth_popup_window,
            DesktopSettingsField::Valid(false)
        ));
        assert!(matches!(fields.channel, DesktopSettingsField::Absent));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn invalid_fields_fail_independently_and_unknown_fields_survive_save() {
        let (root, settings) = file();
        std::fs::create_dir_all(settings.path.parent().unwrap()).unwrap();
        std::fs::write(
            &settings.path,
            r#"{"unknown":1,"updates":{"channel":"bad","custom":2}}"#,
        )
        .unwrap();
        let DesktopSettingsRead::Ready { fields, .. } = settings.read().await else {
            panic!("expected ready")
        };
        assert!(matches!(fields.channel, DesktopSettingsField::Invalid(_)));
        assert!(matches!(
            fields.allow_test_auth_popup_window,
            DesktopSettingsField::Absent
        ));
        settings
            .save_updates(PartialDesktopUpdatePreferences {
                allow_test_auth_popup_window: Some(true),
                channel: Some(DesktopUpdateChannel::Stable),
            })
            .await
            .unwrap();
        let raw: Value =
            dsh_prelude::serde_json::from_str(&std::fs::read_to_string(&settings.path).unwrap())
                .unwrap();
        assert_eq!(raw["unknown"], json!(1));
        assert_eq!(raw["updates"]["custom"], json!(2));
        assert_eq!(raw["updates"]["channel"], json!("stable"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn channel_boundary_validation() {
        assert!(is_desktop_update_channel(&json!("nightly")));
        assert!(is_desktop_update_channel(&json!("stable")));
        assert!(!is_desktop_update_channel(&json!("beta")));
    }
}
