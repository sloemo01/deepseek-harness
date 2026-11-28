//! Device-local shortcut preference storage owned by the Desktop shell.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use dsh_prelude::tokio::sync::Mutex;

/// Local input platform values used by shortcut preference resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutPlatform {
    MacOs,
    Windows,
    Linux,
}

impl ShortcutPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacOs => "darwin",
            Self::Windows => "win32",
            Self::Linux => "linux",
        }
    }
}

/// Atomic filesystem adapter backing one `keybindings.json` document.
#[derive(Clone, Debug)]
pub struct DesktopKeybindingStorage {
    path: PathBuf,
}

impl DesktopKeybindingStorage {
    pub fn new(user_data: impl AsRef<Path>) -> Self {
        Self {
            path: user_data.as_ref().join("keybindings.json"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Missing configuration is meaningful absence; every other filesystem error is retained.
    pub async fn read(&self) -> io::Result<Option<String>> {
        match dsh_prelude::tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => Ok(Some(raw)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Replace the complete document atomically with owner-only file permissions and an
    /// owner-only containing directory. The temporary file never survives a successful rename.
    pub async fn write(&self, raw: &str) -> io::Result<()> {
        write_file_atomic(&self.path, raw).await
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

async fn write_file_atomic(path: &Path, raw: &str) -> io::Result<()> {
    let directory = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "keybindings path has no parent",
        )
    })?;
    dsh_prelude::tokio::fs::create_dir_all(directory).await?;
    set_mode(directory, 0o700)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "keybindings path is invalid")
        })?;
    let temporary = directory.join(format!(".{file_name}.{}.tmp", std::process::id()));
    let write_result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        set_mode(&temporary, 0o600)?;
        file.write_all(raw.as_bytes())?;
        file.sync_all()
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    #[cfg(windows)]
    if path.exists() {
        fs::remove_file(path)?;
    }
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// Minimal accepted-state notification emitted after a committed write. Runtime shortcut
/// parsing and conflict resolution are owned by the client-shortcuts migration unit; the
/// desktop-owned piece here deliberately publishes only committed raw documents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopKeybindingSnapshot {
    pub sequence: u64,
    pub raw: String,
}

/// Single-writer transaction coordinator for the device configuration. Writes are serialized
/// exactly as the oracle's promise queue serialized them, and publication happens only after
/// the atomic replacement commits.
pub struct DesktopKeybindings {
    storage: DesktopKeybindingStorage,
    platform: ShortcutPlatform,
    writes: Mutex<()>,
    sequence: Mutex<u64>,
    publish: Box<dyn Fn(DesktopKeybindingSnapshot) + Send + Sync>,
}

impl DesktopKeybindings {
    pub fn storage(&self) -> &DesktopKeybindingStorage {
        &self.storage
    }

    pub fn platform(&self) -> ShortcutPlatform {
        self.platform
    }

    pub async fn read_current_raw(&self) -> io::Result<Option<String>> {
        let _serialized = self.writes.lock().await;
        self.storage.read().await
    }

    pub async fn write_raw(&self, raw: impl Into<String>) -> io::Result<()> {
        let raw = raw.into();
        let _serialized = self.writes.lock().await;
        self.storage.write(&raw).await?;
        let mut sequence = self.sequence.lock().await;
        *sequence += 1;
        (self.publish)(DesktopKeybindingSnapshot {
            sequence: *sequence,
            raw,
        });
        Ok(())
    }
}

/// Open the device configuration with atomic replacement.
pub fn desktop_keybindings(
    user_data: impl AsRef<Path>,
    platform: ShortcutPlatform,
    publish: impl Fn(DesktopKeybindingSnapshot) + Send + Sync + 'static,
) -> Arc<DesktopKeybindings> {
    Arc::new(DesktopKeybindings {
        storage: DesktopKeybindingStorage::new(user_data),
        platform,
        writes: Mutex::new(()),
        sequence: Mutex::new(0),
        publish: Box::new(publish),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn atomic_write_uses_owner_only_file_and_publishes_after_commit() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = std::env::temp_dir().join(format!(
                "dsh-u018a-keys-{}-{}",
                std::process::id(),
                dsh_prelude::chrono::Utc::now()
                    .timestamp_nanos_opt()
                    .unwrap_or_default()
            ));
            fs::create_dir_all(&root).unwrap();
            let published = Arc::new(StdMutex::new(Vec::new()));
            let published_clone = Arc::clone(&published);
            let store = desktop_keybindings(&root, ShortcutPlatform::MacOs, move |snapshot| {
                published_clone.lock().unwrap().push(snapshot);
            });
            store.write_raw("{\"schemaVersion\":1}\n").await.unwrap();
            assert_eq!(
                store.read_current_raw().await.unwrap().as_deref(),
                Some("{\"schemaVersion\":1}\n")
            );
            assert_eq!(published.lock().unwrap().len(), 1);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(root.join("keybindings.json"))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o600
                );
            }
            let _ = fs::remove_dir_all(root);
        });
    }
}
