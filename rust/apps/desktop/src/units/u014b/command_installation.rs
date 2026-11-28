//! Reversible command-link ownership.
//!
//! This is a direct port of `apps/desktop/src/command-installation.ts`: the
//! installer observes a fixed command path, binds every destructive action to
//! the fingerprint shown to the user, preserves pre-existing entries in random
//! sibling backup files, and never follows or overwrites a changed entry.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use dsh_prelude::anyhow::{Context as _, Error, anyhow, bail, ensure};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json;
use dsh_prelude::tokio::fs;
use dsh_prelude::uuid::Uuid;
use dsh_util_atomic_write::{
    FileLockOptions, WriteFileAtomicOptions, with_file_lock, write_file_atomic,
};
use sha2::{Digest, Sha256};

/// Fixed installation locations supplied by the Desktop shell.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct FileCommandInstallation {
    pub destination: String,
    pub launcher: String,
    pub link_helper: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum EntryKind {
    Symlink,
    Missing,
    File,
    Unsupported,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub kind: EntryKind,
    pub fingerprint: String,
    pub target: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Backup {
    pub name: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct Receipt {
    pub schema_version: u8,
    pub launcher: String,
    pub installed_fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<Backup>,
}

/// State displayed before a command-management operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct CommandInspection {
    pub fingerprint: String,
    pub destination: String,
    pub launcher: String,
    pub kind: EntryKind,
    pub managed: bool,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserved_backup: Option<String>,
}

/// A declined stale operation or a command entry outside this installer's ownership.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandInstallationError {
    pub code: String,
    message: String,
}

impl CommandInstallationError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CommandInstallationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandInstallationError {}

fn coded(code: &'static str, message: &'static str) -> Error {
    CommandInstallationError::new(code, message).into()
}

/// Stable machine-routable code for worker responses.
pub fn command_error_code(error: &Error) -> &str {
    error
        .downcast_ref::<CommandInstallationError>()
        .map_or("EIO", |error| error.code.as_str())
}

fn digest_text(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn digest_json(value: &impl Serialize) -> String {
    digest_text(&serde_json::to_string(value).expect("command fingerprint serialization"))
}

fn receipt_path(options: &FileCommandInstallation) -> PathBuf {
    Path::new(&options.destination)
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(".dsh-desktop-command.json")
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn fields_digest_json(kind: EntryKind, fields: &[String], target: Option<&str>) -> String {
    let fields = serde_json::to_string(fields).expect("field serialization");
    match target {
        Some(target) => format!(
            "{{\"kind\":{},\"fields\":{},\"target\":{}}}",
            serde_json::to_string(kind.as_str()).expect("kind serialization"),
            fields,
            serde_json::to_string(target).expect("target serialization")
        ),
        None => format!(
            "{{\"kind\":{},\"fields\":{}}}",
            serde_json::to_string(kind.as_str()).expect("kind serialization"),
            fields
        ),
    }
}

impl EntryKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Symlink => "symlink",
            Self::Missing => "missing",
            Self::File => "file",
            Self::Unsupported => "unsupported",
        }
    }
}

async fn read_entry(path: &Path) -> dsh_prelude::anyhow::Result<Entry> {
    let info = match fs::symlink_metadata(path).await {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Entry {
                kind: EntryKind::Missing,
                fingerprint: digest_text("\"missing\""),
                target: None,
            });
        }
        Err(error) => return Err(error.into()),
    };
    #[cfg(unix)]
    let fields = {
        use std::os::unix::fs::MetadataExt;
        [
            info.dev(),
            info.ino(),
            info.mode().into(),
            info.uid().into(),
            info.gid().into(),
            info.size(),
            info.mtime_nsec() as u64,
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
    };
    #[cfg(not(unix))]
    let fields = {
        let modified = info
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_nanos() as u64);
        [
            0_u64,
            0,
            if info.file_type().is_symlink() {
                0o120000
            } else {
                0o100000
            },
            0,
            0,
            info.len(),
            modified,
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
    };
    if info.file_type().is_symlink() {
        let target = path_string(&fs::read_link(path).await?);
        return Ok(Entry {
            kind: EntryKind::Symlink,
            fingerprint: digest_text(&fields_digest_json(
                EntryKind::Symlink,
                &fields,
                Some(&target),
            )),
            target: Some(target),
        });
    }
    let kind = if info.is_file() {
        EntryKind::File
    } else {
        EntryKind::Unsupported
    };
    Ok(Entry {
        kind,
        fingerprint: digest_text(&fields_digest_json(kind, &fields, None)),
        target: None,
    })
}

fn valid_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn valid_backup_name(value: &str) -> bool {
    let Some(uuid) = value.strip_prefix(".dsh-command-backup-") else {
        return false;
    };
    uuid.len() == 36
        && uuid.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
            }
        })
}

async fn read_receipt(
    options: &FileCommandInstallation,
) -> dsh_prelude::anyhow::Result<Option<Receipt>> {
    let path = receipt_path(options);
    let info = match fs::symlink_metadata(&path).await {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !info.is_file() || info.len() > 8192 {
        return Err(coded("EOWNERSHIP", "Invalid command ownership record."));
    }
    let text = fs::read_to_string(&path).await?;
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return Err(coded("EOWNERSHIP", "Invalid command ownership record.")),
    };
    let Some(record) = value.as_object() else {
        return Err(coded("EOWNERSHIP", "Invalid command ownership record."));
    };
    let launcher = record.get("launcher").and_then(|value| value.as_str());
    let installed = record
        .get("installedFingerprint")
        .and_then(|value| value.as_str());
    if record.get("schemaVersion").and_then(|value| value.as_u64()) != Some(1)
        || launcher.is_none_or(|value| !Path::new(value).is_absolute())
        || installed.is_none_or(|value| !valid_hex64(value))
    {
        return Err(coded("EOWNERSHIP", "Invalid command ownership record."));
    }
    let backup = match record.get("backup") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => {
            let Some(candidate) = value.as_object() else {
                return Err(coded("EOWNERSHIP", "Invalid command backup record."));
            };
            let name = candidate.get("name").and_then(|value| value.as_str());
            let fingerprint = candidate
                .get("fingerprint")
                .and_then(|value| value.as_str());
            if name.is_none_or(|value| !valid_backup_name(value))
                || fingerprint.is_none_or(|value| !valid_hex64(value))
            {
                return Err(coded("EOWNERSHIP", "Invalid command backup record."));
            }
            Some(Backup {
                name: name.expect("checked").to_owned(),
                fingerprint: fingerprint.expect("checked").to_owned(),
            })
        }
    };
    Ok(Some(Receipt {
        schema_version: 1,
        launcher: launcher.expect("checked").to_owned(),
        installed_fingerprint: installed.expect("checked").to_owned(),
        backup,
    }))
}

async fn available(path: &Path) -> dsh_prelude::anyhow::Result<bool> {
    match fs::metadata(path).await {
        Ok(info) => {
            if !info.is_file() {
                return Ok(false);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Ok(info.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            {
                Ok(true)
            }
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

struct Snapshot {
    entry: Entry,
    receipt: Option<Receipt>,
    state: CommandInspection,
}

fn snapshot_fingerprint(entry: &Entry, receipt: &Option<Receipt>) -> String {
    let entry_json = serde_json::to_string(&entry.fingerprint).expect("fingerprint serialization");
    let body = match receipt {
        Some(receipt) => format!(
            "{{\"entry\":{},\"receipt\":{}}}",
            entry_json,
            serde_json::to_string(receipt).expect("receipt serialization")
        ),
        None => format!("{{\"entry\":{entry_json}}}"),
    };
    digest_text(&body)
}

async fn read_snapshot(options: &FileCommandInstallation) -> dsh_prelude::anyhow::Result<Snapshot> {
    let destination = Path::new(&options.destination);
    let entry = read_entry(destination).await?;
    let receipt = read_receipt(options).await?;
    let backup_path = receipt.as_ref().and_then(|receipt| {
        receipt.backup.as_ref().map(|backup| {
            path_string(
                &Path::new(&options.destination)
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .join(&backup.name),
            )
        })
    });
    let managed = receipt.as_ref().is_some_and(|receipt| {
        entry.kind == EntryKind::Symlink
            && entry.target.as_deref() == Some(receipt.launcher.as_str())
            && entry.fingerprint == receipt.installed_fingerprint
    });
    let state = CommandInspection {
        fingerprint: snapshot_fingerprint(&entry, &receipt),
        destination: options.destination.clone(),
        launcher: options.launcher.clone(),
        kind: entry.kind,
        managed,
        available: available(destination).await?,
        target: entry.target.clone(),
        backup: backup_path,
        preserved_backup: None,
    };
    Ok(Snapshot {
        entry,
        receipt,
        state,
    })
}

/// Read the command and receipt without changing either.
pub async fn inspect_file_command(
    options: &FileCommandInstallation,
) -> dsh_prelude::anyhow::Result<CommandInspection> {
    Ok(read_snapshot(options).await?.state)
}

fn aggregate_message(first: &Error, second: &Error, message: &str) -> Error {
    anyhow!("{message}: {first:#}; {second:#}")
}

fn restore_entry<'a>(
    options: &'a FileCommandInstallation,
    source: &'a Path,
    destination: &'a Path,
    expected: Option<&'a str>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = dsh_prelude::anyhow::Result<()>> + Send + 'a>>
{
    Box::pin(async move {
        let entry = read_entry(source).await?;
        if let Some(expected) = expected {
            ensure!(
                entry.fingerprint == expected,
                coded("EOWNERSHIP", "Command backup changed.")
            );
        }
        if !matches!(entry.kind, EntryKind::Symlink | EntryKind::File) {
            return Err(coded("EOWNERSHIP", "Command backup is unavailable."));
        }
        if expected.is_some() {
            let claimed = withdraw(options, source, &entry).await?;
            let Some(claimed) = claimed else {
                return Err(coded("EOWNERSHIP", "Command backup is unavailable."));
            };
            if let Err(error) = restore_entry(options, &claimed, destination, None).await {
                if let Err(restore_error) = restore_entry(options, &claimed, source, None).await {
                    return Err(aggregate_message(
                        &error,
                        &restore_error,
                        &format!("The command backup is preserved at {}", claimed.display()),
                    ));
                }
                return Err(error);
            }
            return Ok(());
        }
        link_entry(options, source, destination).await?;
        if read_entry(destination).await?.fingerprint != entry.fingerprint {
            return Err(coded(
                "EOWNERSHIP",
                "Command backup changed during restoration.",
            ));
        }
        fs::remove_file(source).await?;
        Ok(())
    })
}

async fn link_entry(
    options: &FileCommandInstallation,
    source: &Path,
    destination: &Path,
) -> dsh_prelude::anyhow::Result<()> {
    // macOS Node link() follows symlinks; the helper preserves symlink identity
    // and refuses occupied destinations. Keep that security boundary explicit.
    if cfg!(target_os = "macos") {
        let status = dsh_prelude::tokio::process::Command::new(&options.link_helper)
            .arg(source)
            .arg(destination)
            .status()
            .await
            .with_context(|| "failed to start command link helper")?;
        ensure!(status.success(), "command link helper failed");
        Ok(())
    } else {
        fs::hard_link(source, destination).await?;
        Ok(())
    }
}

async fn withdraw(
    options: &FileCommandInstallation,
    destination: &Path,
    expected: &Entry,
) -> dsh_prelude::anyhow::Result<Option<PathBuf>> {
    if expected.kind == EntryKind::Missing {
        return Ok(None);
    }
    if expected.kind == EntryKind::Unsupported {
        return Err(coded(
            "EUNSUPPORTED",
            "The command path is not a file or symbolic link.",
        ));
    }
    let path = destination
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(format!(".dsh-command-backup-{}", Uuid::new_v4()));
    fs::rename(destination, &path).await?;
    if read_entry(&path).await?.fingerprint != expected.fingerprint {
        if let Err(error) = restore_entry(options, &path, destination, None).await {
            return Err(anyhow!(
                "The command changed; its entry is preserved at {}: {error:#}",
                path.display()
            ));
        }
        return Err(coded("ESTALE", "The command changed after confirmation."));
    }
    Ok(Some(path))
}

fn backup_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

async fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Install or repair a link, keeping the previous launcher available for removal.
pub async fn install_file_command(
    options: &FileCommandInstallation,
    expected: &str,
) -> dsh_prelude::anyhow::Result<CommandInspection> {
    let destination = Path::new(&options.destination);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).await?;
    }
    let receipt_file = receipt_path(options);
    with_file_lock(
        &receipt_file,
        || async move {
            let Snapshot {
                state,
                entry,
                receipt,
            } = read_snapshot(options).await?;
            ensure!(
                state.fingerprint == expected,
                coded("ESTALE", "The command changed after confirmation.")
            );
            ensure!(
                available(Path::new(&options.launcher)).await?,
                coded("ENOENT", "The installed launcher is unavailable.")
            );
            let moved = withdraw(options, destination, &entry).await?;
            let pending = destination
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(format!(".dsh-command-new-{}", Uuid::new_v4()));
            let mut created: Option<Entry> = None;
            let operation = async {
                #[cfg(unix)]
                fs::symlink(&options.launcher, &pending).await?;
                #[cfg(windows)]
                fs::symlink_file(&options.launcher, &pending).await?;
                let created_entry = read_entry(&pending).await?;
                created = Some(created_entry.clone());
                link_entry(options, &pending, destination).await?;
                let backup = if state.managed || moved.is_none() {
                    receipt.as_ref().and_then(|receipt| receipt.backup.clone())
                } else {
                    moved.as_ref().map(|moved| Backup {
                        name: backup_name(moved),
                        fingerprint: entry.fingerprint.clone(),
                    })
                };
                let next = Receipt {
                    schema_version: 1,
                    launcher: options.launcher.clone(),
                    installed_fingerprint: created_entry.fingerprint,
                    backup,
                };
                write_file_atomic(
                    receipt_path(options),
                    format!("{}\n", serde_json::to_string(&next)?),
                    WriteFileAtomicOptions {
                        mode: 0o644,
                        dir_mode: None,
                    },
                )
                .await?;
                dsh_prelude::anyhow::Result::<()>::Ok(())
            }
            .await;
            let cleanup = remove_if_exists(&pending).await;
            if let Err(error) = operation {
                if let Some(created) = created {
                    if read_entry(destination).await?.fingerprint == created.fingerprint {
                        if let Some(rollback) = withdraw(options, destination, &created).await? {
                            fs::remove_file(rollback).await?;
                        }
                    }
                }
                if let Some(moved) = &moved {
                    if let Err(restore_error) =
                        restore_entry(options, moved, destination, Some(&entry.fingerprint)).await
                    {
                        return Err(aggregate_message(
                            &error,
                            &restore_error,
                            &format!("The previous command is preserved at {}", moved.display()),
                        ));
                    }
                }
                return Err(error);
            }
            cleanup?;
            if state.managed {
                if let Some(moved) = moved {
                    fs::remove_file(moved).await?;
                }
            }
            let result = inspect_file_command(options).await?;
            let previous_backup = receipt.as_ref().and_then(|receipt| {
                receipt.backup.as_ref().map(|backup| {
                    Path::new(&options.destination)
                        .parent()
                        .unwrap_or_else(|| Path::new(""))
                        .join(&backup.name)
                })
            });
            if let Some(previous_backup) = previous_backup {
                if !state.managed && read_entry(&previous_backup).await?.kind != EntryKind::Missing
                {
                    return Ok(CommandInspection {
                        preserved_backup: Some(path_string(&previous_backup)),
                        ..result
                    });
                }
            }
            Ok(result)
        },
        FileLockOptions {
            wait_ms: Some(5000),
        },
    )
    .await
    .map_err(|error| anyhow!(error.to_string()))?
}

/// Remove only a recorded Desktop link and restore its unchanged previous entry.
pub async fn remove_file_command(
    options: &FileCommandInstallation,
    expected: &str,
) -> dsh_prelude::anyhow::Result<CommandInspection> {
    let destination = Path::new(&options.destination);
    let receipt_file = receipt_path(options);
    with_file_lock(
        &receipt_file,
        || async move {
            let Snapshot {
                state,
                entry,
                receipt,
            } = read_snapshot(options).await?;
            ensure!(
                state.fingerprint == expected,
                coded("ESTALE", "The command changed after confirmation.")
            );
            let Some(receipt) = receipt else {
                return Ok(state);
            };
            let backup = receipt.backup.as_ref().map(|backup| {
                Path::new(&options.destination)
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .join(&backup.name)
            });
            if state.managed {
                if let (Some(backup), Some(record)) = (&backup, &receipt.backup) {
                    if read_entry(backup).await?.fingerprint != record.fingerprint {
                        bail!(coded(
                            "EOWNERSHIP",
                            "The previous command backup changed or is missing."
                        ));
                    }
                }
                let removed = withdraw(options, destination, &entry).await?;
                let operation = async {
                    if let Some(backup) = &backup {
                        restore_entry(
                            options,
                            backup,
                            destination,
                            receipt
                                .backup
                                .as_ref()
                                .map(|backup| backup.fingerprint.as_str()),
                        )
                        .await?;
                    }
                    fs::remove_file(receipt_path(options)).await?;
                    dsh_prelude::anyhow::Result::<()>::Ok(())
                }
                .await;
                if let Err(error) = operation {
                    if let Some(removed) = &removed {
                        let rollback = async {
                            if read_entry(destination).await?.kind == EntryKind::Missing {
                                restore_entry(
                                    options,
                                    removed,
                                    destination,
                                    Some(&entry.fingerprint),
                                )
                                .await
                            } else {
                                fs::remove_file(removed).await?;
                                Ok(())
                            }
                        }
                        .await;
                        if let Err(restore_error) = rollback {
                            return Err(aggregate_message(
                                &error,
                                &restore_error,
                                &format!(
                                    "The Desktop command link is preserved at {}",
                                    removed.display()
                                ),
                            ));
                        }
                    }
                    return Err(error);
                }
                if let Some(removed) = removed {
                    fs::remove_file(removed).await?;
                }
            } else {
                // Another installer owns the current entry. Keep it and the old backup.
                fs::remove_file(receipt_path(options)).await?;
            }
            let result = inspect_file_command(options).await?;
            if !state.managed {
                if let Some(backup) = backup {
                    if read_entry(&backup).await?.kind != EntryKind::Missing {
                        return Ok(CommandInspection {
                            preserved_backup: Some(path_string(&backup)),
                            ..result
                        });
                    }
                }
            }
            Ok(result)
        },
        FileLockOptions {
            wait_ms: Some(5000),
        },
    )
    .await
    .map_err(|error| anyhow!(error.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_receipt_patterns() {
        assert!(valid_hex64(&"a".repeat(64)));
        assert!(!valid_hex64(&"A".repeat(64)));
        assert!(valid_backup_name(
            ".dsh-command-backup-123e4567-e89b-42d3-a456-426614174000"
        ));
        assert!(!valid_backup_name(
            ".dsh-command-backup-123E4567-e89b-42d3-a456-426614174000"
        ));
    }
}
