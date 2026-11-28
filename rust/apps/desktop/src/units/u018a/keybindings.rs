//! Device-local shortcut preferences in Desktop userData; writes share one serialized
//! coordinator and are committed through atomic replacement.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use dsh_prelude::serde::{Deserialize, Serialize};

use super::shortcuts::{
    BindingIssue, ShortcutDefinition, ShortcutDevicePlatform, ShortcutDocument,
    ShortcutDocumentParse, ShortcutEdit, ShortcutRuntime, edit_shortcut_document,
    effective_shortcuts, parse_shortcut_document,
};

/// Compatibility name for the platform type used by the Desktop constructor.
pub type ShortcutPlatform = ShortcutDevicePlatform;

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
    /// owner-only containing directory.
    pub async fn write(&self, raw: &str) -> io::Result<()> {
        write_file_atomic(&self.path, raw).await
    }
}

async fn write_file_atomic(path: &Path, raw: &str) -> io::Result<()> {
    let directory = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "keybindings path has no parent",
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(directory)?;
    }
    #[cfg(not(unix))]
    dsh_prelude::tokio::fs::create_dir_all(directory).await?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "keybindings path is invalid")
        })?;
    let random = dsh_prelude::uuid::Uuid::new_v4().simple().to_string();
    let temporary = directory.join(format!("{file_name}.{}.tmp", &random[..12]));
    let write_result = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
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

/// Opaque accepted-state identity, invalidated by configuration and catalog changes.
pub type ShortcutRevision = String;

/// Read state retains the last accepted document on failure; loading does not enable commands.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct ShortcutConfigSnapshot {
    pub revision: ShortcutRevision,
    /// Monotonic within one storage-owner lifetime; clients discard out-of-order replies.
    pub sequence: u64,
    pub document: ShortcutDocument,
    pub status: ShortcutConfigStatus,
    pub error: Option<ShortcutConfigError>,
    pub using_defaults: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum ShortcutConfigStatus {
    Loading,
    Ready,
    Unreadable,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum ShortcutConfigError {
    Read,
    Invalid,
    Future,
}

/// Save failures never replace effective preferences.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShortcutSaveResult {
    pub status: ShortcutSaveStatus,
    pub snapshot: ShortcutConfigSnapshot,
    pub issue: Option<BindingIssue>,
    pub conflicts: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum ShortcutSaveStatus {
    Saved,
    Stale,
    Unreadable,
    WriteFailed,
    NotReady,
    Conflict,
}

fn initial_shortcut_config() -> ShortcutConfigSnapshot {
    ShortcutConfigSnapshot {
        revision: dsh_prelude::uuid::Uuid::new_v4().to_string(),
        sequence: 0,
        document: ShortcutDocument::default(),
        status: ShortcutConfigStatus::Loading,
        error: None,
        using_defaults: true,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RawState {
    Unknown,
    Known(Option<String>),
}

struct PersistenceState {
    snapshot: ShortcutConfigSnapshot,
    raw: RawState,
    definitions: Option<Vec<ShortcutDefinition>>,
    active: bool,
}

/// Single-writer coordinator matching the TypeScript `ShortcutPersistence` lifecycle.
pub struct DesktopKeybindings {
    storage: DesktopKeybindingStorage,
    runtime: ShortcutRuntime,
    platform: ShortcutDevicePlatform,
    reread_before_write: bool,
    queue: dsh_prelude::tokio::sync::Mutex<()>,
    state: Mutex<PersistenceState>,
    publish: Box<dyn Fn(ShortcutConfigSnapshot) + Send + Sync>,
}

impl DesktopKeybindings {
    pub fn storage(&self) -> &DesktopKeybindingStorage {
        &self.storage
    }

    pub fn platform(&self) -> ShortcutDevicePlatform {
        self.platform
    }

    fn snapshot(&self) -> ShortcutConfigSnapshot {
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .snapshot
            .clone()
    }

    fn accept(&self, mutate: impl FnOnce(&mut ShortcutConfigSnapshot)) {
        let snapshot = {
            let mut state = self.state.lock().expect("shortcut persistence poisoned");
            mutate(&mut state.snapshot);
            state.snapshot.sequence += 1;
            state.snapshot.revision = dsh_prelude::uuid::Uuid::new_v4().to_string();
            state.snapshot.clone()
        };
        if !self
            .state
            .lock()
            .expect("shortcut persistence poisoned")
            .active
        {
            return;
        }
        // The oracle isolates subscriber failures from persistence. `catch_unwind` is the
        // closest native containment for a synchronous subscriber panic.
        let _ = catch_unwind(AssertUnwindSafe(|| (self.publish)(snapshot)));
    }

    /// Install or revoke a product catalog and invalidate drafts from its previous lifetime.
    pub fn set_definitions(&self, definitions: Option<Vec<ShortcutDefinition>>) {
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .definitions = definitions;
        self.accept(|_| {});
    }

    /// Stop accepting edits or publishing late completions.
    pub fn dispose(&self) {
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .active = false;
    }

    /// Read the current file; failures retain the last accepted document and disable writes.
    pub async fn read_current(&self) -> ShortcutConfigSnapshot {
        let _serialized = self.queue.lock().await;
        self.read_unlocked().await
    }

    async fn read_unlocked(&self) -> ShortcutConfigSnapshot {
        let raw = match self.storage.read().await {
            Ok(raw) => raw,
            Err(_) => {
                let should_publish = self
                    .state
                    .lock()
                    .expect("shortcut persistence poisoned")
                    .snapshot
                    .error
                    != Some(ShortcutConfigError::Read);
                if should_publish {
                    self.accept(|snapshot| {
                        snapshot.status = ShortcutConfigStatus::Unreadable;
                        snapshot.error = Some(ShortcutConfigError::Read);
                    });
                }
                return self.snapshot();
            }
        };
        {
            let state = self.state.lock().expect("shortcut persistence poisoned");
            if state.raw == RawState::Known(raw.clone())
                && state.snapshot.error != Some(ShortcutConfigError::Read)
            {
                return state.snapshot.clone();
            }
        }
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .raw = RawState::Known(raw.clone());
        match parse_shortcut_document(raw.as_deref()) {
            ShortcutDocumentParse::Accepted(document) => self.accept(|snapshot| {
                snapshot.document = document;
                snapshot.status = ShortcutConfigStatus::Ready;
                snapshot.error = None;
                snapshot.using_defaults = raw.is_none();
            }),
            ShortcutDocumentParse::Invalid => self.accept(|snapshot| {
                snapshot.status = ShortcutConfigStatus::Unreadable;
                snapshot.error = Some(ShortcutConfigError::Invalid);
            }),
            ShortcutDocumentParse::Future => self.accept(|snapshot| {
                snapshot.status = ShortcutConfigStatus::Unreadable;
                snapshot.error = Some(ShortcutConfigError::Future);
            }),
        }
        self.snapshot()
    }

    fn save_result(
        &self,
        status: ShortcutSaveStatus,
        issue: Option<BindingIssue>,
        conflicts: Vec<String>,
    ) -> ShortcutSaveResult {
        ShortcutSaveResult {
            status,
            snapshot: self.snapshot(),
            issue,
            conflicts,
        }
    }

    /// Compare the draft revision, validate the complete candidate, then persist before publishing.
    pub async fn edit(&self, edit: ShortcutEdit, revision: &str) -> ShortcutSaveResult {
        let _serialized = self.queue.lock().await;
        if self.reread_before_write {
            self.read_unlocked().await;
        }
        let (active, definitions) = {
            let state = self.state.lock().expect("shortcut persistence poisoned");
            (state.active, state.definitions.clone())
        };
        let snapshot = self.snapshot();
        if !active || definitions.is_none() || snapshot.status == ShortcutConfigStatus::Loading {
            return self.save_result(ShortcutSaveStatus::NotReady, None, Vec::new());
        }
        if revision != snapshot.revision {
            return self.save_result(ShortcutSaveStatus::Stale, None, Vec::new());
        }
        if snapshot.status == ShortcutConfigStatus::Unreadable {
            return self.save_result(ShortcutSaveStatus::Unreadable, None, Vec::new());
        }
        let definitions = definitions.expect("checked");
        if let ShortcutEdit::Set { id, .. } | ShortcutEdit::Reset { id } = &edit {
            if !definitions
                .iter()
                .any(|row| &row.id == id && row.fixed.is_none())
            {
                return self.save_result(ShortcutSaveStatus::NotReady, None, Vec::new());
            }
        }
        let document =
            edit_shortcut_document(&snapshot.document, &edit, self.runtime, self.platform);
        let rows = effective_shortcuts(&definitions, &document, self.runtime, self.platform);
        let edited_id = match &edit {
            ShortcutEdit::Set { id, .. } | ShortcutEdit::Reset { id } => Some(id.as_str()),
            ShortcutEdit::ResetAll => None,
        };
        let invalid = rows.iter().find(|row| {
            (matches!(edit, ShortcutEdit::ResetAll) || Some(row.id.as_str()) == edited_id)
                && (row.issue.is_some() || !row.conflicts.is_empty())
        });
        let displaced = match &edit {
            ShortcutEdit::Set { id, .. } => rows
                .iter()
                .find(|row| row.conflicts.iter().any(|conflict| conflict == id)),
            _ => None,
        };
        if invalid.is_some() || displaced.is_some() {
            let conflicts = invalid
                .filter(|row| !row.conflicts.is_empty())
                .map(|row| row.conflicts.clone())
                .or_else(|| displaced.map(|row| vec![row.id.clone()]))
                .unwrap_or_default();
            return self.save_result(
                ShortcutSaveStatus::Conflict,
                invalid.and_then(|row| row.issue),
                conflicts,
            );
        }
        let mut raw = dsh_prelude::serde_json::to_string_pretty(&document)
            .expect("shortcut document serialization is infallible");
        raw.push('\n');
        if self.storage.write(&raw).await.is_err() {
            return self.save_result(ShortcutSaveStatus::WriteFailed, None, Vec::new());
        }
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .raw = RawState::Known(Some(raw));
        self.accept(|snapshot| {
            snapshot.document = document;
            snapshot.status = ShortcutConfigStatus::Ready;
            snapshot.error = None;
            snapshot.using_defaults = false;
        });
        self.save_result(ShortcutSaveStatus::Saved, None, Vec::new())
    }

    /// Read the raw document through the same serialized queue. This is a storage-owner
    /// diagnostic operation, not part of the renderer contract.
    pub async fn read_current_raw(&self) -> io::Result<Option<String>> {
        let _serialized = self.queue.lock().await;
        self.storage.read().await
    }
}

/// Open the device configuration with atomic replacement.
pub fn desktop_keybindings(
    user_data: impl AsRef<Path>,
    platform: ShortcutDevicePlatform,
    publish: impl Fn(ShortcutConfigSnapshot) + Send + Sync + 'static,
) -> Arc<DesktopKeybindings> {
    Arc::new(DesktopKeybindings {
        storage: DesktopKeybindingStorage::new(user_data),
        runtime: ShortcutRuntime::Desktop,
        platform,
        reread_before_write: false,
        queue: dsh_prelude::tokio::sync::Mutex::new(()),
        state: Mutex::new(PersistenceState {
            snapshot: initial_shortcut_config(),
            raw: RawState::Unknown,
            definitions: None,
            active: true,
        }),
        publish: Box::new(publish),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u018a::shortcuts::{ShortcutBinding, ShortcutModifier};
    use std::sync::Mutex as StdMutex;

    fn definitions() -> Vec<ShortcutDefinition> {
        let mut defaults = std::collections::BTreeMap::new();
        for profile in ["desktop:macos", "desktop:windows", "desktop:linux"] {
            defaults.insert(
                profile.into(),
                ShortcutBinding {
                    code: "KeyB".into(),
                    second_code: None,
                    modifiers: vec![ShortcutModifier::Primary],
                },
            );
        }
        vec![ShortcutDefinition {
            id: "test.toggle".into(),
            defaults,
            fixed: None,
        }]
    }

    #[test]
    fn persists_null_bindings_and_retains_future_version_bytes() {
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
            let first = desktop_keybindings(&root, ShortcutPlatform::Windows, move |snapshot| {
                published_clone.lock().unwrap().push(snapshot);
            });
            first.set_definitions(Some(definitions()));
            let snapshot = first.read_current().await;
            let result = first
                .edit(
                    ShortcutEdit::Set {
                        id: "test.toggle".into(),
                        binding: None,
                    },
                    &snapshot.revision,
                )
                .await;
            assert_eq!(result.status, ShortcutSaveStatus::Saved);
            let saved: dsh_prelude::serde_json::Value = dsh_prelude::serde_json::from_str(
                &fs::read_to_string(root.join("keybindings.json")).unwrap(),
            )
            .unwrap();
            assert!(saved["profiles"]["desktop:windows"]["test.toggle"].is_null());
            assert_eq!(saved["schemaVersion"], 2);

            let original = "{\"schemaVersion\":7,\"custom\":\"retain exactly\"}\n";
            fs::write(root.join("keybindings.json"), original).unwrap();
            let unreadable = first.read_current().await;
            assert_eq!(unreadable.error, Some(ShortcutConfigError::Future));
            let result = first
                .edit(ShortcutEdit::ResetAll, &unreadable.revision)
                .await;
            assert_eq!(result.status, ShortcutSaveStatus::Unreadable);
            assert_eq!(
                fs::read_to_string(root.join("keybindings.json")).unwrap(),
                original
            );
            first.dispose();
            let _ = fs::remove_dir_all(root);
        });
    }
}
