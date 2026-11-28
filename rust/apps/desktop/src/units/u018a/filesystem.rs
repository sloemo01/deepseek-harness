//! Desktop-owned filesystem behavior: settings initialization, safe recursive cleanup,
//! and durable update-cleanup diagnostics.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use dsh_prelude::{
    anyhow::{Result, anyhow},
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Resolved popup preference; channel failures do not disable a valid popup preference.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopSettings {
    pub updates: DesktopUpdatePopupSettings,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopUpdatePopupSettings {
    pub allow_test_auth_popup_window: bool,
}

fn settings_path(user_data: &Path) -> PathBuf {
    user_data.join("desktop").join("settings.json")
}

fn inspect_popup_preference(document: &Value) -> Result<Option<bool>> {
    if !document.is_object() {
        return Err(anyhow!("desktop settings: invalid: structure"));
    }
    let Some(updates) = document.get("updates") else {
        return Ok(None);
    };
    if !updates.is_object() {
        return Err(anyhow!("desktop settings: invalid: structure"));
    }
    match updates.get("allowTestAuthPopupWindow") {
        None => Ok(None),
        Some(value) if value.is_boolean() => Ok(value.as_bool()),
        Some(_) => Err(anyhow!(
            "desktop settings: invalid: field allowTestAuthPopupWindow"
        )),
    }
}

async fn read_settings_document(path: &Path) -> Result<Option<Value>> {
    match dsh_prelude::tokio::fs::read_to_string(path).await {
        Ok(raw) => {
            let value: Value = dsh_prelude::serde_json::from_str(&raw)
                .map_err(|_| anyhow!("desktop settings: invalid: json"))?;
            if !value.is_object()
                || value
                    .get("updates")
                    .is_some_and(|updates| !updates.is_object())
            {
                return Err(anyhow!("desktop settings: invalid: structure"));
            }
            Ok(Some(value))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

const INITIAL_SETTINGS: &str =
    "{\n  \"updates\": {\n    \"allowTestAuthPopupWindow\": false\n  }\n}\n";

/// Initialize the shared settings document explicitly at startup, then resolve the
/// popup preference. Existing files, including invalid files, are never replaced.
pub async fn read_desktop_settings(user_data: impl AsRef<Path>) -> DesktopSettings {
    match read_desktop_settings_result(user_data.as_ref()).await {
        Ok(settings) => settings,
        Err(error) => {
            let path = settings_path(user_data.as_ref());
            dsh_prelude::tracing::warn!(
                path = %path.display(),
                error = %error,
                "desktop settings: using defaults because settings could not be loaded"
            );
            DesktopSettings {
                updates: DesktopUpdatePopupSettings {
                    allow_test_auth_popup_window: false,
                },
            }
        }
    }
}

async fn read_desktop_settings_result(user_data: &Path) -> Result<DesktopSettings> {
    let path = settings_path(user_data);
    if read_settings_document(&path).await?.is_none() {
        let parent = path.parent().expect("settings path has a parent");
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(parent)?;
        }
        #[cfg(not(unix))]
        fs::create_dir_all(parent)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let create = options.open(&path).and_then(|mut file| {
            file.write_all(INITIAL_SETTINGS.as_bytes())?;
            file.sync_all()
        });
        match create {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    let document = read_settings_document(&path)
        .await?
        .ok_or_else(|| anyhow!("desktop settings: initialization did not create the document"))?;
    Ok(DesktopSettings {
        updates: DesktopUpdatePopupSettings {
            allow_test_auth_popup_window: inspect_popup_preference(&document)?.unwrap_or(false),
        },
    })
}

/// Filesystem operation on a retired target; not evidence that a future download will fail.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum UpdateCleanupOperation {
    List,
    Remove,
}

/// Structured facts from one failed cleanup operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateCleanupFailure {
    pub operation: UpdateCleanupOperation,
    pub path: PathBuf,
    pub code: Option<String>,
    pub reason: String,
}

/// Flush one cleanup warning to disk; diagnostic failure falls back to stderr without
/// reviving a target.
pub fn record_update_cleanup_failure(directory: impl AsRef<Path>, failure: &UpdateCleanupFailure) {
    fn quoted(value: impl Serialize) -> String {
        dsh_prelude::serde_json::to_string(&value).expect("cleanup scalar serializes")
    }
    let time = dsh_prelude::chrono::Utc::now()
        .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true);
    let code = failure
        .code
        .as_ref()
        .map_or_else(|| "null".to_owned(), quoted);
    // JSON.stringify emits fields in insertion order with no whitespace. Build the
    // object explicitly because serde_json maps do not guarantee that order.
    let entry = format!(
        "{{\"time\":{},\"event\":\"update-cache-cleanup-failed\",\"operation\":{},\"path\":{},\"code\":{},\"reason\":{}}}",
        quoted(time),
        quoted(failure.operation),
        quoted(failure.path.to_string_lossy()),
        code,
        quoted(&failure.reason),
    );
    let result = (|| -> io::Result<()> {
        fs::create_dir_all(directory.as_ref())?;
        let path = directory.as_ref().join("update-cleanup.jsonl");
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        writeln!(file, "{entry}")?;
        file.sync_all()
    })();
    if let Err(error) = result {
        eprintln!("desktop update: could not persist cleanup warning {entry} {error}");
    }
}

/// Remove an owned directory and its contents, unlinking root and nested links without
/// visiting their targets. Missing roots are ignored; existing roots must be directories
/// or links.
pub fn remove_owned_directory(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    let stat = match fs::symlink_metadata(path) {
        Ok(stat) => stat,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if stat.file_type().is_symlink() {
        return fs::remove_file(path);
    }
    if !stat.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "desktop project: owned directory path is not a directory: {}",
                path.display()
            ),
        ));
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let child = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() && !file_type.is_symlink() {
            remove_owned_directory(&child)?;
        } else {
            fs::remove_file(&child)?;
        }
    }
    fs::remove_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_directory(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("dsh-u018a-{name}-{}-{unique}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn remove_owned_directory_does_not_follow_root_links() {
        let root = temporary_directory("owned");
        let target = root.join("target");
        let link = root.join("link");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("kept"), b"kept").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(unix)]
        {
            remove_owned_directory(&link).unwrap();
            assert!(!link.exists());
            assert!(target.join("kept").exists());
        }
        remove_owned_directory(&root).unwrap();
    }

    #[test]
    fn settings_initialize_with_popup_disabled() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = temporary_directory("settings");
            let settings = read_desktop_settings(&root).await;
            assert!(!settings.updates.allow_test_auth_popup_window);
            assert_eq!(
                fs::read_to_string(root.join("desktop/settings.json")).unwrap(),
                INITIAL_SETTINGS
            );
            remove_owned_directory(&root).unwrap();
        });
    }
}
