//! Private, bounded, owner-scoped files for converted and recalculated Office outputs.

use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::units::u037a::sha256::sha256;
use dsh_prelude::tokio::fs;
use dsh_prelude::tokio::sync::Mutex;
use dsh_prelude::uuid::Uuid;

use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};

/// Limits and location of the output store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputStoreOptions {
    /// Absolute directory owned by the store; created on first save with owner-only permissions.
    pub root: String,
    /// Milliseconds a saved file is kept before deletion.
    pub retention_ms: u64,
    /// Inclusive bytes across retained files; older files are deleted first to make room.
    pub max_bytes: u64,
}

#[derive(Clone, Debug)]
struct Entry {
    path: String,
    directory: String,
    owner: String,
    bytes: u64,
    generation: u64,
}

#[derive(Debug, Default)]
struct StoreState {
    entries: HashMap<String, Entry>,
    order: VecDeque<String>,
    bytes: u64,
    disposed: bool,
    next_generation: u64,
}

fn hex_prefix(bytes: &[u8], length: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(length);
    for byte in bytes.iter().take((length + 1) / 2) {
        output.push(HEX[(byte >> 4) as usize] as char);
        if output.len() < length {
            output.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    output
}

/// Directory name for one owner, independent of characters the owner id may contain.
pub fn owner_directory(owner: &str) -> String {
    let digest = sha256(owner.as_bytes());
    format!("session-{}", hex_prefix(&digest, 24))
}

fn output_file_name(name: &str) -> String {
    Path::new(name)
        .file_name()
        .map(|part| part.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Create an output's private directory and write its file, removing the directory when either step fails.
pub async fn write_output(
    directory: impl AsRef<Path>,
    path: impl AsRef<Path>,
    data: &[u8],
) -> std::io::Result<()> {
    let directory = directory.as_ref();
    let path = path.as_ref();
    let result = async {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(directory)?;
        }
        #[cfg(not(unix))]
        fs::create_dir_all(directory).await?;

        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        use std::io::Write;
        file.write_all(data)?;
        file.sync_all()?;
        Ok::<(), std::io::Error>(())
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_dir_all(directory).await;
    }
    result
}

fn is_owner_directory(name: &str) -> bool {
    name.len() == 32
        && name.starts_with("session-")
        && name[8..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn is_output_directory(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        match index {
            8 | 13 | 18 | 23 => {
                if *byte != b'-' {
                    return false;
                }
            }
            14 => {
                if *byte != b'4' {
                    return false;
                }
            }
            19 => {
                if !matches!(*byte, b'8' | b'9' | b'a' | b'b') {
                    return false;
                }
            }
            _ => {
                if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(byte)) {
                    return false;
                }
            }
        }
    }
    true
}

/// List real subdirectories whose names match the store-generated shape for this level.
pub async fn generated_directories(directory: impl AsRef<Path>, owner_level: bool) -> Vec<String> {
    let directory = directory.as_ref();
    let mut entries = match fs::read_dir(directory).await {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut result = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let generated = if owner_level {
            is_owner_directory(&name)
        } else {
            is_output_directory(&name)
        };
        if generated && entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
            result.push(directory.join(name).to_string_lossy().into_owned());
        }
    }
    result
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

type Warn = Arc<dyn Fn(String) + Send + Sync>;

/// Delete output directories, including earlier process leftovers, older than retention.
async fn sweep_expired_root(root: &str, retention_ms: u64, warn: &Warn) {
    let cutoff = millis(SystemTime::now()).saturating_sub(retention_ms);
    for owner in generated_directories(root, true).await {
        for directory in generated_directories(&owner, false).await {
            match fs::symlink_metadata(&directory).await {
                Ok(metadata)
                    if metadata.file_type().is_dir()
                        && millis(metadata.modified().unwrap_or(UNIX_EPOCH)) < cutoff =>
                {
                    if let Err(error) = fs::remove_dir_all(&directory).await {
                        warn(format!(
                            "office-kit: could not sweep output {}: {}",
                            directory, error
                        ));
                    }
                }
                Ok(_) => {}
                Err(error) => warn(format!(
                    "office-kit: could not sweep output {}: {}",
                    directory, error
                )),
            }
        }
        // A directory that still holds another process's output, or no longer exists, is left as is.
        let _ = fs::remove_dir(PathBuf::from(owner)).await;
    }
}

/// Keeps each saved output in its own private directory under a per-owner directory.
///
/// Files leave when retention expires, when newer files need the byte budget, when their owner is
/// released, and when the store is disposed. A failed deletion is reported and retained for retry.
/// Startup sweeps only consider real directories with the exact generated names.
pub struct OutputStore {
    options: OutputStoreOptions,
    warn: Warn,
    state: Arc<Mutex<StoreState>>,
    saving: Mutex<()>,
    sweep_handle: StdMutex<Option<dsh_prelude::tokio::task::JoinHandle<()>>>,
    sweep_done: AtomicBool,
}

impl OutputStore {
    /// Create a store. Cleanup failures are passed to `warn` and otherwise contained.
    pub fn new(options: OutputStoreOptions, warn: Warn) -> Self {
        let sweep_handle = dsh_prelude::tokio::runtime::Handle::try_current()
            .ok()
            .map(|_| {
                let root = options.root.clone();
                let retention_ms = options.retention_ms;
                let sweep_warn = Arc::clone(&warn);
                dsh_prelude::tokio::spawn(async move {
                    sweep_expired_root(&root, retention_ms, &sweep_warn).await;
                })
            });
        Self {
            options,
            warn,
            state: Arc::new(Mutex::new(StoreState::default())),
            saving: Mutex::new(()),
            sweep_handle: StdMutex::new(sweep_handle),
            sweep_done: AtomicBool::new(false),
        }
    }

    /// Save one output for an owner. Saves run one at a time so the byte budget is exact.
    pub async fn save(
        &self,
        owner: &str,
        name: &str,
        data: &[u8],
    ) -> Result<String, OfficeKitError> {
        let _save_order = self.saving.lock().await;
        self.wait_for_sweep().await;
        let mut state = self.state.lock().await;
        if state.disposed {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::Unavailable,
                "The document converter is unavailable.",
            ));
        }
        if data.len() as u64 > self.options.max_bytes {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::OutputTooLarge,
                format!(
                    "The output exceeds the {}-byte output store limit.",
                    self.options.max_bytes
                ),
            ));
        }
        for oldest in state.order.iter().cloned().collect::<Vec<_>>() {
            if state.bytes + data.len() as u64 <= self.options.max_bytes {
                break;
            }
            let Some(entry) = state.entries.get(&oldest).cloned() else {
                continue;
            };
            Self::remove_locked(&mut state, &entry, &self.warn).await;
        }
        if state.bytes + data.len() as u64 > self.options.max_bytes {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::Unavailable,
                "Earlier outputs could not be deleted to make room for this output.",
            ));
        }

        let directory = Path::new(&self.options.root)
            .join(owner_directory(owner))
            .join(Uuid::new_v4().to_string());
        let path = directory.join(output_file_name(name));
        let first = write_output(&directory, &path, data).await;
        if let Err(error) = first {
            if error.kind() != ErrorKind::NotFound {
                return Err(OfficeKitError::with_cause(
                    OfficeKitErrorCode::Unavailable,
                    "The document converter output could not be saved.",
                    error,
                ));
            }
            // A concurrent release, or another process's sweep, removed the empty owner directory.
            write_output(&directory, &path, data)
                .await
                .map_err(|error| {
                    OfficeKitError::with_cause(
                        OfficeKitErrorCode::Unavailable,
                        "The document converter output could not be saved.",
                        error,
                    )
                })?;
        }

        state.next_generation += 1;
        let generation = state.next_generation;
        let path_string = path.to_string_lossy().into_owned();
        let entry = Entry {
            path: path_string.clone(),
            directory: directory.to_string_lossy().into_owned(),
            owner: owner.to_owned(),
            bytes: data.len() as u64,
            generation,
        };
        state.entries.insert(path_string.clone(), entry);
        state.order.push_back(path_string.clone());
        state.bytes += data.len() as u64;

        let state_ref = Arc::clone(&self.state);
        let retention = Duration::from_millis(self.options.retention_ms);
        let warn = Arc::clone(&self.warn);
        let timer_path = path_string.clone();
        dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::time::sleep(retention).await;
            let mut state = state_ref.lock().await;
            let Some(entry) = state.entries.get(&timer_path).cloned() else {
                return;
            };
            if entry.generation == generation {
                OutputStore::remove_locked(&mut state, &entry, &warn).await;
            }
        });
        Ok(path_string)
    }

    /// Delete every file saved for an owner. Failed deletions are reported and retained for retry.
    pub async fn release(&self, owner: &str) {
        let mut state = self.state.lock().await;
        let entries: Vec<Entry> = state
            .entries
            .values()
            .filter(|entry| entry.owner == owner)
            .cloned()
            .collect();
        for entry in entries {
            Self::remove_locked(&mut state, &entry, &self.warn).await;
        }
        drop(state);
        self.remove_empty(Path::new(&self.options.root).join(owner_directory(owner)))
            .await;
    }

    /// Refuse further saves and delete every file this store saved, retrying earlier failures once more.
    pub async fn dispose(&self) {
        {
            let mut state = self.state.lock().await;
            state.disposed = true;
        }
        let _save_order = self.saving.lock().await;
        self.wait_for_sweep().await;
        let owners = {
            let state = self.state.lock().await;
            state
                .entries
                .values()
                .map(|entry| entry.owner.clone())
                .collect::<std::collections::BTreeSet<_>>()
        };
        for owner in owners {
            self.release(&owner).await;
        }
    }

    async fn remove_locked(state: &mut StoreState, entry: &Entry, warn: &Warn) -> bool {
        if state.entries.get(&entry.path).is_none() {
            return true;
        }
        match fs::remove_dir_all(&entry.directory).await {
            Ok(()) => {
                state.entries.remove(&entry.path);
                state.order.retain(|path| path != &entry.path);
                state.bytes = state.bytes.saturating_sub(entry.bytes);
                true
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                state.entries.remove(&entry.path);
                state.order.retain(|path| path != &entry.path);
                state.bytes = state.bytes.saturating_sub(entry.bytes);
                true
            }
            Err(error) => {
                warn(format!(
                    "office-kit: could not delete output {}: {}",
                    entry.path, error
                ));
                false
            }
        }
    }

    async fn remove_empty(&self, directory: PathBuf) {
        // A directory that still holds another process's output, or no longer exists, is left as is.
        let _ = fs::remove_dir(directory).await;
    }

    /// Complete the startup sweep before the first serialized save or dispose cleanup.
    async fn wait_for_sweep(&self) {
        if self.sweep_done.load(Ordering::SeqCst) {
            return;
        }
        let handle = self.sweep_handle.lock().unwrap().take();
        if let Some(handle) = handle {
            let _ = handle.await;
        } else {
            sweep_expired_root(&self.options.root, self.options.retention_ms, &self.warn).await;
        }
        self.sweep_done.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dsh_prelude::tokio::fs;

    use super::{OutputStore, OutputStoreOptions, generated_directories, owner_directory};

    #[test]
    fn generated_names_are_stable_and_independent() {
        assert_eq!(owner_directory("owner").len(), 32);
        assert!(owner_directory("owner").starts_with("session-"));
        assert_eq!(owner_directory("a/b"), owner_directory("a/b"));
    }

    #[test]
    fn store_saves_evicts_releases_and_sweeps_only_generated_directories() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let root = std::env::temp_dir().join(format!(
                    "office-kit-store-test-{}",
                    dsh_prelude::uuid::Uuid::new_v4()
                ));
                let warnings = Arc::new(std::sync::Mutex::new(Vec::new()));
                let warnings_ref = Arc::clone(&warnings);
                let store = OutputStore::new(
                    OutputStoreOptions {
                        root: root.to_string_lossy().into_owned(),
                        retention_ms: 60_000,
                        max_bytes: 5,
                    },
                    Arc::new(move |message| warnings_ref.lock().unwrap().push(message)),
                );
                let first = store.save("session/a", "one.txt", b"123").await.unwrap();
                let second = store.save("session/a", "two.txt", b"456").await.unwrap();
                assert!(fs::metadata(&first).await.is_err());
                assert_eq!(fs::read(&second).await.unwrap(), b"456");
                store.release("session/a").await;
                assert!(fs::metadata(&second).await.is_err());
                assert!(generated_directories(&root, true).await.is_empty());
                store.dispose().await;
                assert!(store.save("session/a", "x", b"x").await.is_err());
                assert!(warnings.lock().unwrap().is_empty());
                let _ = fs::remove_dir_all(&root).await;
            });
    }
}
